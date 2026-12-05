//! Scanning a Root Folder (docs/spec/scanning.md).
//!
//! [`scan`] is the first scan's fast walk: a metadata-only pass that records every
//! audio file as a Song (root-relative path, size, modified time, this device's file
//! ID and the cloud-only flag) without reading any file. [`read_tags`] then reads the
//! Tags of local Songs on background threads that never download. The audio key,
//! matching moved files and marking Songs Missing are separate steps built on top.

mod cloud;
#[cfg(target_os = "macos")]
mod macos;
mod read_tags;
pub mod rules;
mod tracer;
mod walk;
#[cfg(windows)]
mod windows;

use std::collections::HashSet;
use std::path::PathBuf;

use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use uuid::Uuid;

use crate::app_data::now_ms;
use crate::library::Library;

pub use cloud::{DownloadsForbidden, forbid_downloads_on_this_thread, is_download_refused};
pub use read_tags::{TagBatch, TagProgress, TagReading, read_tags};
pub use rules::FileKind;
pub use tracer::{SongEntry, list_songs};
pub use walk::{FileId, FoundFile, Walk, WalkProblem, walk};

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("can't list the Root Folder {path}: {source}")]
    RootFolder {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("the Library has no Root Folder")]
    NoRootFolder,
    #[error("the Library is open read-only")]
    ReadOnly,
    #[error("couldn't start the tag readers: {0}")]
    Workers(String),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// What a [`scan`] found and changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    /// Audio files seen in the Root Folder.
    pub audio_files: usize,
    /// Of those, how many are cloud-only.
    pub cloud_only: usize,
    /// Songs created for audio files at paths no Song had.
    pub new_songs: usize,
    /// Playlist files seen (imported by later work).
    pub playlist_files: usize,
    /// Present Songs whose file wasn't seen at their path. They are left alone here;
    /// matching moved files and marking Songs Missing come later.
    pub not_seen: usize,
    /// Folders and files the walk couldn't look at.
    pub problems: Vec<WalkProblem>,
}

/// Walks the Library's Root Folder, reading metadata only, and records what it finds
/// in the working copy.
///
/// For each audio file, the Song at the same root-relative path is updated (size,
/// modified time, cloud-only flag, `last_seen_at`, this device's file ID); a path no
/// Song has becomes a new Song with `tags_state = 'pending'`. If a Song's size or
/// modified time changed since its Tags were read, its Tags are marked `stale`.
///
/// Nothing is deleted or marked Missing, and no file is read: the walk never
/// downloads a cloud-only file. `device_id` is this device's ID from `device.json`.
pub fn scan(library: &mut Library, device_id: Uuid) -> Result<ScanReport, ScanError> {
    let root = library.root_folder().to_owned();
    // The walk reads no file contents; this makes sure nothing it calls can download.
    let guard = forbid_downloads_on_this_thread();
    if let Err(e) = &guard {
        log::warn!("couldn't forbid downloads on the scan thread: {e}");
    }
    let walk = walk(&root).map_err(|source| ScanError::RootFolder { path: root, source })?;
    drop(guard);
    record(library, device_id, &walk, now_ms())
}

/// Writes a walk's audio files into the working copy, in one transaction.
fn record(
    library: &mut Library,
    device_id: Uuid,
    walk: &Walk,
    now: i64,
) -> Result<ScanReport, ScanError> {
    let mut report = ScanReport {
        problems: walk.problems.clone(),
        ..ScanReport::default()
    };
    let tx = library.conn().unchecked_transaction()?;
    let root_folder_id: i64 = tx
        .query_row("SELECT min(id) FROM root_folder", [], |r| r.get(0))
        .optional()?
        .flatten()
        .ok_or(ScanError::NoRootFolder)?;
    let device = device_id.as_bytes().as_slice();
    let mut seen = HashSet::new();
    {
        // A missing Song that reappears at its path is the same Song, present again.
        // If several Songs share the path, prefer the present one; telling them apart
        // is the matching step's job.
        let mut find = tx.prepare_cached(
            "SELECT id, size, mtime FROM song
             WHERE root_folder_id = ?1 AND rel_path = ?2
             ORDER BY status = 'present' DESC, first_seen_at
             LIMIT 1",
        )?;
        let mut update = tx.prepare_cached(
            "UPDATE song SET
                 size = ?2, mtime = ?3, is_cloud_only = ?4, last_seen_at = ?5,
                 status = CASE status WHEN 'missing' THEN 'present' ELSE status END,
                 tags_state = CASE WHEN ?6 AND tags_state = 'read' THEN 'stale'
                                   ELSE tags_state END,
                 -- A changed file's loudness is measured again.
                 loudness_lufs = CASE WHEN ?6 THEN NULL ELSE loudness_lufs END,
                 true_peak = CASE WHEN ?6 THEN NULL ELSE true_peak END
             WHERE id = ?1",
        )?;
        let mut insert = tx.prepare_cached(
            "INSERT INTO song (id, root_folder_id, rel_path, status, size, mtime,
                               is_cloud_only, tags_state, first_seen_at, last_seen_at)
             VALUES (?1, ?2, ?3, 'present', ?4, ?5, ?6, 'pending', ?7, ?7)",
        )?;
        // One file ID per Song per device. A file ID now at this path belongs to this
        // Song, even if another Song had it before (the file moved, or the OS reused it).
        let mut forget_old_id = tx.prepare_cached(
            "DELETE FROM song_file_id WHERE song_id = ?1 AND device_id = ?2 AND file_id <> ?3",
        )?;
        let mut record_id = tx.prepare_cached(
            "INSERT INTO song_file_id (song_id, device_id, file_id) VALUES (?1, ?2, ?3)
             ON CONFLICT (device_id, file_id) DO UPDATE SET song_id = excluded.song_id",
        )?;

        for file in &walk.files {
            match file.kind {
                FileKind::Playlist => {
                    report.playlist_files += 1;
                    continue;
                }
                FileKind::Audio => {}
            }
            report.audio_files += 1;
            report.cloud_only += usize::from(file.cloud_only);
            let size = i64::try_from(file.size).unwrap_or(i64::MAX);

            let existing: Option<(Vec<u8>, Option<i64>, Option<i64>)> = find
                .query_row(params![root_folder_id, file.rel_path], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .optional()?;
            let song_id = match existing {
                Some((id, old_size, old_mtime)) => {
                    let changed = old_size != Some(size) || old_mtime != Some(file.mtime_ms);
                    update.execute(params![
                        id,
                        size,
                        file.mtime_ms,
                        file.cloud_only,
                        now,
                        changed
                    ])?;
                    id
                }
                None => {
                    let id = Uuid::now_v7().as_bytes().to_vec();
                    insert.execute(params![
                        id,
                        root_folder_id,
                        file.rel_path,
                        size,
                        file.mtime_ms,
                        file.cloud_only,
                        now
                    ])?;
                    report.new_songs += 1;
                    id
                }
            };
            if let Some(file_id) = &file.file_id {
                forget_old_id.execute(params![song_id, device, file_id.as_bytes()])?;
                record_id.execute(params![song_id, device, file_id.as_bytes()])?;
            }
            seen.insert(song_id);
        }

        let mut present =
            tx.prepare("SELECT id FROM song WHERE root_folder_id = ?1 AND status = 'present'")?;
        let ids = present.query_map([root_folder_id], |r| r.get::<_, Vec<u8>>(0))?;
        for id in ids {
            report.not_seen += usize::from(!seen.contains(&id?));
        }
    }
    tx.commit()?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_data::AppData;
    use walk::tests::touch;

    struct Fixture {
        _dir: tempfile::TempDir,
        music: PathBuf,
        library: Library,
        device: Uuid,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let app = AppData::at(dir.path().join("app-data"));
        let music = dir.path().join("Music");
        std::fs::create_dir(&music).unwrap();
        let library = Library::create(&app, &music).unwrap();
        Fixture {
            music: library.root_folder().to_owned(),
            library,
            device: Uuid::now_v7(),
            _dir: dir,
        }
    }

    #[derive(Debug, PartialEq)]
    struct Row {
        rel_path: String,
        status: String,
        size: i64,
        mtime: i64,
        is_cloud_only: bool,
        tags_state: String,
    }

    fn songs(library: &Library) -> Vec<Row> {
        let mut stmt = library
            .conn()
            .prepare(
                "SELECT rel_path, status, size, mtime, is_cloud_only, tags_state
                 FROM song ORDER BY rel_path",
            )
            .unwrap();
        stmt.query_map([], |r| {
            Ok(Row {
                rel_path: r.get(0)?,
                status: r.get(1)?,
                size: r.get(2)?,
                mtime: r.get(3)?,
                is_cloud_only: r.get(4)?,
                tags_state: r.get(5)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    }

    fn song_id(library: &Library, rel_path: &str) -> Vec<u8> {
        library
            .conn()
            .query_row("SELECT id FROM song WHERE rel_path = ?1", [rel_path], |r| {
                r.get(0)
            })
            .unwrap()
    }

    fn set_mtime(path: &std::path::Path, ms: u64) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms))
            .unwrap();
    }

    #[test]
    fn a_first_scan_creates_pending_songs_for_audio_files_only() {
        let mut f = fixture();
        touch(&f.music, "Artist/Album/01 Song.mp3");
        touch(&f.music, "Artist/Album/cover.jpg");
        touch(&f.music, "Mix.m3u");
        touch(&f.music, ".hidden/secret.flac");
        set_mtime(&f.music.join("Artist/Album/01 Song.mp3"), 1_700_000_000_000);

        let report = scan(&mut f.library, f.device).unwrap();

        assert_eq!(
            songs(&f.library),
            [Row {
                rel_path: "Artist/Album/01 Song.mp3".into(),
                status: "present".into(),
                size: 1,
                mtime: 1_700_000_000_000,
                is_cloud_only: false,
                tags_state: "pending".into(),
            }]
        );
        assert_eq!(report.audio_files, 1);
        assert_eq!(report.new_songs, 1);
        assert_eq!(report.playlist_files, 1);
        assert_eq!(report.cloud_only, 0);
        let id = song_id(&f.library, "Artist/Album/01 Song.mp3");
        assert_eq!(id.len(), 16);
        assert_eq!(Uuid::from_slice(&id).unwrap().get_version_num(), 7);
    }

    #[test]
    fn rescanning_keeps_songs_and_updates_size_and_mtime() {
        let mut f = fixture();
        touch(&f.music, "a.flac");
        scan(&mut f.library, f.device).unwrap();
        let id = song_id(&f.library, "a.flac");
        f.library
            .conn()
            .execute(
                "UPDATE song SET tags_state = 'read', loudness_lufs = -9.0, true_peak = 0.5",
                [],
            )
            .unwrap();

        std::fs::write(f.music.join("a.flac"), b"longer").unwrap();
        set_mtime(&f.music.join("a.flac"), 1_800_000_000_000);
        let report = scan(&mut f.library, f.device).unwrap();

        assert_eq!(report.new_songs, 0);
        assert_eq!(song_id(&f.library, "a.flac"), id);
        let rows = songs(&f.library);
        assert_eq!(rows[0].size, 6);
        assert_eq!(rows[0].mtime, 1_800_000_000_000);
        assert_eq!(rows[0].tags_state, "stale");
        let measured: Option<f64> = f
            .library
            .conn()
            .query_row("SELECT loudness_lufs FROM song", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            measured, None,
            "a changed file's loudness is measured again"
        );
    }

    #[test]
    fn unchanged_files_keep_their_read_tags() {
        let mut f = fixture();
        touch(&f.music, "a.flac");
        scan(&mut f.library, f.device).unwrap();
        f.library
            .conn()
            .execute("UPDATE song SET tags_state = 'read'", [])
            .unwrap();

        scan(&mut f.library, f.device).unwrap();

        assert_eq!(songs(&f.library)[0].tags_state, "read");
    }

    #[test]
    fn records_this_devices_file_id() {
        let mut f = fixture();
        touch(&f.music, "a.flac");

        scan(&mut f.library, f.device).unwrap();
        scan(&mut f.library, f.device).unwrap();

        let ids: Vec<(Vec<u8>, Vec<u8>)> = f
            .library
            .conn()
            .prepare("SELECT song_id, device_id FROM song_file_id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            ids,
            [(song_id(&f.library, "a.flac"), f.device.as_bytes().to_vec())]
        );
    }

    #[test]
    fn file_ids_are_kept_per_device() {
        let mut f = fixture();
        touch(&f.music, "a.flac");
        let other_device = Uuid::now_v7();

        scan(&mut f.library, f.device).unwrap();
        scan(&mut f.library, other_device).unwrap();

        let count: i64 = f
            .library
            .conn()
            .query_row("SELECT count(*) FROM song_file_id", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn vanished_files_are_reported_not_deleted_or_marked() {
        let mut f = fixture();
        touch(&f.music, "a.flac");
        touch(&f.music, "b.flac");
        scan(&mut f.library, f.device).unwrap();

        std::fs::remove_file(f.music.join("b.flac")).unwrap();
        let report = scan(&mut f.library, f.device).unwrap();

        assert_eq!(report.not_seen, 1);
        let rows = songs(&f.library);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r.status == "present"));
    }

    #[test]
    fn a_missing_song_whose_file_returns_is_present_again() {
        let mut f = fixture();
        touch(&f.music, "a.flac");
        scan(&mut f.library, f.device).unwrap();
        f.library
            .conn()
            .execute("UPDATE song SET status = 'missing'", [])
            .unwrap();

        scan(&mut f.library, f.device).unwrap();

        assert_eq!(songs(&f.library)[0].status, "present");
    }

    #[test]
    fn unlistable_subfolders_are_reported_and_the_rest_is_scanned() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut f = fixture();
            touch(&f.music, "ok.mp3");
            touch(&f.music, "Locked/inside.mp3");
            let locked = f.music.join("Locked");
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            if std::fs::read_dir(&locked).is_ok() {
                // Running as root: permissions don't lock anything.
                std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
                return;
            }

            let report = scan(&mut f.library, f.device);
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();

            let report = report.unwrap();
            assert_eq!(report.audio_files, 1);
            assert_eq!(report.problems.len(), 1);
            assert_eq!(report.problems[0].path, locked);
        }
    }

    /// Run with `cargo test -p opentransorma-core --release -- --ignored --nocapture`.
    #[test]
    #[ignore = "creates 100k files; run by hand to measure"]
    fn walks_100k_files_in_seconds() {
        let mut f = fixture();
        for album in 0..1000 {
            let folder = f.music.join(format!("Artist {}/Album {album}", album / 10));
            std::fs::create_dir_all(&folder).unwrap();
            for track in 0..100 {
                std::fs::write(folder.join(format!("{track:02} Track.flac")), b"").unwrap();
            }
        }

        let started = std::time::Instant::now();
        let walk = walk(&f.music).unwrap();
        let walked = started.elapsed();
        let first = scan(&mut f.library, f.device).unwrap();
        let first_scan = started.elapsed() - walked;
        let started = std::time::Instant::now();
        scan(&mut f.library, f.device).unwrap();
        let rescan = started.elapsed();

        println!("walk {walked:?}, first scan {first_scan:?}, rescan {rescan:?}");
        assert_eq!(walk.files.len(), 100_000);
        assert_eq!(first.new_songs, 100_000);
        assert!(walked.as_secs() < 10);
    }
}
