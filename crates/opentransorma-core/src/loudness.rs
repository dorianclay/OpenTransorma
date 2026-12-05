//! Background EBU R128 measurement of Songs without ReplayGain tags, stored in the
//! Library Database (`song.loudness_lufs`, `song.true_peak`) and never written to the
//! file (docs/spec/queue-and-playback.md, "Playback").
//!
//! The Library handle isn't shared across threads, so the work is split three ways:
//!
//! 1. [`songs_to_measure`] lists a batch of Songs to measure (quick, on the Library).
//! 2. [`spawn_measurement`] measures them on a low-priority thread of its own, with
//!    downloads forbidden, and sends back each result.
//! 3. [`record_measurement`] stores a result (quick, on the Library).
//!
//! The player gets a Song's stored loudness through [`song_loudness`] and
//! [`crate::playback::Player::set_loudness`].

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;

use rusqlite::{OptionalExtension, params};

use crate::library::{Library, LibraryError};
use crate::playback::{
    Gain, Loudness, MeasureError, Measurement, REFERENCE_LUFS, measure_loudness, read_replay_gain,
};

/// A Song waiting to be measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasureJob {
    pub song_id: Vec<u8>,
    /// The Song's file on this device.
    pub path: PathBuf,
}

/// What measuring one Song came to.
#[derive(Debug)]
pub enum MeasureOutcome {
    /// Store it with [`record_measurement`].
    Measured(Measurement),
    /// The file has ReplayGain tags, which win; nothing to store.
    HasReplayGain,
    /// Measuring would download the file; try again once it is local.
    CloudOnly,
    /// The file couldn't be read or decoded.
    Failed(MeasureError),
}

/// Up to `limit` present, local Songs with no stored loudness, in Song-id order
/// starting after `after` (pass the last id of the previous batch to walk the whole
/// Library once; Songs that turn out to have ReplayGain are never stored, so they would
/// otherwise come back every time).
///
/// Cloud-only Songs are left out: measuring must never download.
pub fn songs_to_measure(
    library: &Library,
    after: Option<&[u8]>,
    limit: usize,
) -> rusqlite::Result<Vec<MeasureJob>> {
    let root = library.root_folder();
    let mut stmt = library.conn().prepare(
        "SELECT id, rel_path FROM song
         WHERE status = 'present' AND is_cloud_only = 0 AND loudness_lufs IS NULL
           AND (?1 IS NULL OR id > ?1)
         ORDER BY id
         LIMIT ?2",
    )?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    stmt.query_map(params![after, limit], |r| {
        let rel_path: String = r.get(1)?;
        Ok(MeasureJob {
            song_id: r.get(0)?,
            path: song_path(root, &rel_path),
        })
    })?
    .collect()
}

/// A root-relative path (always `/`-separated) on this device.
fn song_path(root: &Path, rel_path: &str) -> PathBuf {
    rel_path
        .split('/')
        .fold(root.to_owned(), |p, part| p.join(part))
}

/// Measures one Song on the calling thread, unless its file has ReplayGain tags.
/// Never downloads a cloud-only file and never writes to the file.
pub fn measure_song(path: &Path) -> MeasureOutcome {
    {
        // Reading tags must not download either.
        let _guard = crate::scan::forbid_downloads_on_this_thread();
        if read_replay_gain(path).is_some() {
            return MeasureOutcome::HasReplayGain;
        }
    }
    match measure_loudness(path) {
        Ok(m) => MeasureOutcome::Measured(m),
        Err(MeasureError::CloudOnly) => MeasureOutcome::CloudOnly,
        Err(e) => MeasureOutcome::Failed(e),
    }
}

/// Stores a Song's measurement in the working copy.
pub fn record_measurement(
    library: &Library,
    song_id: &[u8],
    measurement: &Measurement,
) -> Result<(), LibraryError> {
    library.require_read_write()?;
    library.conn().execute(
        "UPDATE song SET loudness_lufs = ?2, true_peak = ?3 WHERE id = ?1",
        params![
            song_id,
            measurement.loudness_lufs,
            measurement.true_peak_dbtp
        ],
    )?;
    Ok(())
}

/// A Song's stored loudness, for [`crate::playback::Player::set_loudness`]: track gain
/// from its measurement, and album gain when every present Song of its Album (same
/// Album Artist and Album title, case-insensitively) is measured. `None` when the Song
/// isn't measured.
///
/// Album loudness is approximated as the duration-weighted energy average of its
/// Songs' integrated loudness (close to measuring the Album as one, without the
/// cross-Song gating).
pub fn song_loudness(library: &Library, song_id: &[u8]) -> rusqlite::Result<Option<Loudness>> {
    let conn = library.conn();
    type Row = (Option<f64>, Option<f64>, Option<String>, Option<String>);
    let row: Option<Row> = conn
        .query_row(
            "SELECT loudness_lufs, true_peak, album, album_artist FROM song WHERE id = ?1",
            [song_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((Some(lufs), peak, album, album_artist)) = row else {
        return Ok(None);
    };
    let mut loudness = Loudness::from_measurement(lufs as f32, peak.unwrap_or(0.0) as f32);
    if let Some(album) = album.filter(|a| !a.trim().is_empty()) {
        let mut stmt = conn.prepare(
            "SELECT loudness_lufs, true_peak, duration_ms FROM song
             WHERE status = 'present'
               AND album = ?1 COLLATE NOCASE
               AND coalesce(album_artist, '') = coalesce(?2, '') COLLATE NOCASE",
        )?;
        let songs = stmt
            .query_map(params![album, album_artist], |r| {
                Ok((
                    r.get::<_, Option<f64>>(0)?,
                    r.get::<_, Option<f64>>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if songs.iter().all(|(l, _, _)| l.is_some()) {
            let (mut energy, mut weight, mut album_peak) = (0f64, 0f64, f64::MIN);
            for (l, p, d) in songs {
                let w = d.filter(|d| *d > 0).map_or(1.0, |d| d as f64);
                energy += w * 10f64.powf(l.unwrap_or(0.0) / 10.0);
                weight += w;
                album_peak = album_peak.max(p.unwrap_or(0.0));
            }
            let album_lufs = 10.0 * (energy / weight).log10();
            loudness.album = Some(Gain {
                gain_db: REFERENCE_LUFS - album_lufs as f32,
                peak: Some(10f32.powf(album_peak as f32 / 20.0)),
            });
        }
    }
    Ok(Some(loudness))
}

/// A batch being measured in the background. Dropping it cancels the rest of the
/// batch.
pub struct MeasurementTask {
    results: mpsc::Receiver<(MeasureJob, MeasureOutcome)>,
    cancel: Arc<AtomicBool>,
}

impl MeasurementTask {
    /// Results so far, as they come; the channel closes when the batch is done.
    pub fn results(&self) -> &mpsc::Receiver<(MeasureJob, MeasureOutcome)> {
        &self.results
    }

    /// Stops after the Song being measured now.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for MeasurementTask {
    fn drop(&mut self) {
        // The thread finishes the Song it is on, then stops.
        self.cancel();
    }
}

/// Measures `jobs` one after another on a new low-priority thread (never the playback
/// thread), with downloads forbidden on it.
pub fn spawn_measurement(jobs: Vec<MeasureJob>) -> MeasurementTask {
    let (tx, results) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&cancel);
    thread::Builder::new()
        .name("loudness".into())
        .spawn(move || {
            lower_this_threads_priority();
            for job in jobs {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let outcome = measure_song(&job.path);
                if tx.send((job, outcome)).is_err() {
                    break;
                }
            }
        })
        .expect("failed to spawn the loudness thread");
    MeasurementTask { results, cancel }
}

/// Makes the calling thread background work: below normal CPU (and on macOS, I/O)
/// priority, so measuring never competes with playback or the UI.
fn lower_this_threads_priority() {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: plain call on the current thread with a valid QoS class.
        let r = unsafe {
            libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_BACKGROUND, 0)
        };
        if r != 0 {
            log::debug!("couldn't lower the loudness thread's priority: {r}");
        }
    }
    #[cfg(target_os = "linux")]
    {
        // On Linux, nice values are per thread.
        // SAFETY: plain syscalls on the current thread.
        let r = unsafe {
            let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
            libc::setpriority(libc::PRIO_PROCESS, tid, 10)
        };
        if r != 0 {
            log::debug!("couldn't lower the loudness thread's priority");
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
        };
        // SAFETY: the pseudo-handle for the current thread is always valid.
        let ok = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
        if ok == 0 {
            log::debug!("couldn't lower the loudness thread's priority");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_data::AppData;
    use crate::playback::test_support::write_wav;
    use uuid::Uuid;

    struct Fixture {
        _dir: tempfile::TempDir,
        library: Library,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let app = AppData::at(dir.path().join("app-data"));
        let music = dir.path().join("Music");
        std::fs::create_dir_all(music.join("Album")).unwrap();
        let library = Library::create(&app, &music).unwrap();
        Fixture { _dir: dir, library }
    }

    fn add_song(
        library: &Library,
        rel_path: &str,
        album: Option<&str>,
        cloud_only: bool,
    ) -> Vec<u8> {
        let id = Uuid::now_v7().as_bytes().to_vec();
        library
            .conn()
            .execute(
                "INSERT INTO song (id, root_folder_id, rel_path, is_cloud_only, album,
                                   album_artist, first_seen_at, last_seen_at)
                 VALUES (?1, 1, ?2, ?3, ?4, 'Artist', 0, 0)",
                params![id, rel_path, cloud_only, album],
            )
            .unwrap();
        id
    }

    fn stored(library: &Library, id: &[u8]) -> (Option<f64>, Option<f64>) {
        library
            .conn()
            .query_row(
                "SELECT loudness_lufs, true_peak FROM song WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    }

    #[test]
    fn measures_local_songs_in_the_background_and_stores_the_result() {
        let f = fixture();
        let root = f.library.root_folder().to_owned();
        write_wav(&root.join("Album/one.wav"), 44_100, 2, 1.0);
        let local = add_song(&f.library, "Album/one.wav", Some("Album"), false);
        let cloud = add_song(&f.library, "Album/two.wav", Some("Album"), true);

        let jobs = songs_to_measure(&f.library, None, 10).unwrap();
        assert_eq!(
            jobs,
            [MeasureJob {
                song_id: local.clone(),
                path: root.join("Album").join("one.wav"),
            }],
            "cloud-only Songs are never measured"
        );

        let before = std::fs::read(root.join("Album/one.wav")).unwrap();
        let task = spawn_measurement(jobs);
        let results: Vec<_> = task.results().iter().collect();
        assert_eq!(results.len(), 1);
        let MeasureOutcome::Measured(m) = &results[0].1 else {
            panic!("{:?}", results[0].1);
        };
        record_measurement(&f.library, &local, m).unwrap();
        assert_eq!(
            std::fs::read(root.join("Album/one.wav")).unwrap(),
            before,
            "the file is untouched"
        );

        let (lufs, peak) = stored(&f.library, &local);
        assert!((lufs.unwrap() + 6.7).abs() < 0.5, "{lufs:?}");
        assert!((peak.unwrap() + 6.0).abs() < 0.3, "{peak:?}");
        assert_eq!(stored(&f.library, &cloud), (None, None));
        assert!(songs_to_measure(&f.library, None, 10).unwrap().is_empty());
    }

    #[test]
    fn batches_walk_the_library_once() {
        let f = fixture();
        let ids: Vec<_> = (0..5)
            .map(|i| add_song(&f.library, &format!("{i}.flac"), None, false))
            .collect();
        let first = songs_to_measure(&f.library, None, 3).unwrap();
        let second = songs_to_measure(&f.library, Some(&first[2].song_id), 3).unwrap();
        let seen: Vec<_> = first
            .iter()
            .chain(&second)
            .map(|j| j.song_id.clone())
            .collect();
        assert_eq!(seen, ids);
    }

    #[test]
    fn songs_with_replaygain_are_not_measured() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tagged.flac");
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/audio/tone.flac"
        );
        std::fs::copy(fixture, &path).unwrap();
        {
            use lofty::config::WriteOptions;
            use lofty::prelude::{ItemKey, TagExt};
            use lofty::tag::{Tag, TagType};
            let mut tag = Tag::new(TagType::VorbisComments);
            tag.insert_text(ItemKey::ReplayGainTrackGain, "-3.00 dB".into());
            tag.save_to_path(&path, WriteOptions::default()).unwrap();
        }
        assert!(matches!(measure_song(&path), MeasureOutcome::HasReplayGain));
    }

    #[test]
    fn album_gain_needs_every_song_of_the_album_measured() {
        let f = fixture();
        let a = add_song(&f.library, "a.flac", Some("Album"), false);
        let b = add_song(&f.library, "b.flac", Some("album"), false);
        let m = |lufs| Measurement {
            loudness_lufs: lufs,
            true_peak_dbtp: -1.0,
        };
        record_measurement(&f.library, &a, &m(-10.0)).unwrap();
        let only_a = song_loudness(&f.library, &a).unwrap().unwrap();
        assert_eq!(only_a.track.unwrap().gain_db, -8.0);
        assert_eq!(only_a.album, None, "b isn't measured yet");

        record_measurement(&f.library, &b, &m(-20.0)).unwrap();
        let both = song_loudness(&f.library, &a).unwrap().unwrap();
        // Energy average of -10 and -20 LUFS: about -12.6 LUFS.
        let album = both.album.unwrap().gain_db;
        assert!((album - (-18.0 + 12.6)).abs() < 0.1, "{album}");
        assert_eq!(
            song_loudness(&f.library, &add_song(&f.library, "c.flac", None, false)).unwrap(),
            None
        );
    }
}
