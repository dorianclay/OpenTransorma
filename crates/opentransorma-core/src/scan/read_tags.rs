//! Reading Tags in the background (docs/spec/scanning.md, "First scan", steps 2 and 3).
//!
//! After the fast walk, every present Song whose Tags are `pending` or `stale` and whose
//! file is local is read by a pool of worker threads. Each worker forbids downloads on
//! its own thread before it reads anything, so a file that turns out to be cloud-only
//! fails at once (`EDEADLK` on macOS) and is deferred instead of downloaded. Cloud-only
//! Songs are not even opened: they stay `pending` (or `stale`) until their file is local.
//!
//! Results are written in small batches, each in its own short transaction, so the
//! Library fills in while the workers run. [`TagReading`] gives the caller each batch
//! to record when it suits it (holding the [`Library`] only while recording);
//! [`read_tags`] does the whole loop and reports [`TagProgress`] after every batch.

use std::any::Any;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rusqlite::{Connection, params};
use serde::Serialize;

use super::{ScanError, forbid_downloads_on_this_thread, matching};
use crate::audio_key::{self, AUDIO_KEY_VERSION, AudioKey};
use crate::library::Library;
use crate::playback::{self, PlayerError};
use crate::tags::{self, FileTags, ReadError, Unimportable};

/// How far a [`TagReading`] has got. Serialised for the UI's progress bar.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagProgress {
    /// Local Songs whose Tags are being read.
    pub total: usize,
    /// Of those, how many are finished, whatever the outcome.
    pub done: usize,
    /// Read and recorded.
    pub read: usize,
    /// Couldn't be decoded: now `unimportable`.
    pub unimportable: usize,
    /// Turned out to be cloud-only while being read: deferred, nothing downloaded.
    pub deferred: usize,
    /// Couldn't be read (gone, no permission…); left as they were, to retry later.
    pub failed: usize,
    /// Cloud-only Songs whose Tags aren't known; not read, so nothing is downloaded.
    pub cloud_only: usize,
}

impl TagProgress {
    pub fn is_finished(&self) -> bool {
        self.done >= self.total
    }
}

/// One Song to read.
#[derive(Debug, Clone)]
pub(super) struct Job {
    pub(super) song_id: Vec<u8>,
    pub(super) path: PathBuf,
    /// As listed, so a file that changes before its result is recorded isn't
    /// overwritten with Tags of an older version.
    pub(super) size: Option<i64>,
    pub(super) mtime: Option<i64>,
}

/// What reading one file gave.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// Read, with the file's audio key if it could be computed.
    Read(Box<FileTags>, Option<AudioKey>),
    /// Couldn't be decoded. Whatever Tags could still be read are kept, so the
    /// Housekeeping Crate can show which Song it is.
    Unimportable {
        reason: Unimportable,
        tags: Option<Box<FileTags>>,
    },
    /// Cloud-only: the read was refused rather than download it.
    Deferred,
    Failed(io::Error),
}

/// How worker threads read files. The real one is [`LocalFiles`]; tests inject fakes
/// to check the never-download rule on every OS.
pub(crate) trait FileReader: Send + Sync + 'static {
    /// Called once on each worker thread before it reads anything. Downloads must stay
    /// forbidden on that thread while the returned guard lives. If this fails, the
    /// thread reads nothing.
    fn forbid_downloads(&self) -> io::Result<Box<dyn Any>>;

    fn read(&self, path: &Path) -> Outcome;
}

/// Reads Tags with lofty, checks the player can decode the audio, then computes the
/// audio key.
pub(crate) struct LocalFiles;

impl FileReader for LocalFiles {
    fn forbid_downloads(&self) -> io::Result<Box<dyn Any>> {
        Ok(Box::new(forbid_downloads_on_this_thread()?))
    }

    fn read(&self, path: &Path) -> Outcome {
        match tags::read_file(path) {
            Ok(tags) => match playback::check_decodable(path) {
                Ok(()) => Outcome::Read(Box::new(tags), local_audio_key(path)),
                Err(PlayerError::Open(e)) => outcome(Err(ReadError::from_io(e))),
                Err(e) => Outcome::Unimportable {
                    reason: Unimportable::from_player(&e),
                    tags: Some(Box::new(tags)),
                },
            },
            Err(e) => outcome(Err(e)),
        }
    }
}

/// The audio key of a file whose Tags were just read. Without one the Song can't be
/// matched by its audio, but its Tags still count.
fn local_audio_key(path: &Path) -> Option<AudioKey> {
    match audio_key::audio_key(path) {
        Ok(key) => Some(key),
        Err(e) => {
            log::debug!("no audio key for {}: {e}", path.display());
            None
        }
    }
}

pub(crate) fn outcome(result: Result<FileTags, ReadError>) -> Outcome {
    match result {
        Ok(tags) => Outcome::Read(Box::new(tags), None),
        Err(ReadError::CloudOnly) => Outcome::Deferred,
        Err(ReadError::Unimportable(reason)) => Outcome::Unimportable { reason, tags: None },
        Err(ReadError::Io(e)) => Outcome::Failed(e),
    }
}

/// Results ready to record, from [`TagReading::next_batch`].
#[derive(Debug)]
pub struct TagBatch(Vec<(Job, Outcome)>);

impl TagBatch {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The most results recorded in one transaction.
const MAX_BATCH: usize = 200;
/// How long to gather results for one batch, once the first has arrived.
const BATCH_WINDOW: Duration = Duration::from_millis(150);

/// Reading the Tags of a Library's pending local Songs on background threads.
///
/// ```no_run
/// # use opentransorma_core::{library::Library, scan::TagReading};
/// # fn run(library: &Library) -> Result<(), opentransorma_core::scan::ScanError> {
/// let mut reading = TagReading::start(library)?;
/// while let Some(batch) = reading.next_batch() {
///     let progress = reading.record(library, batch)?;
///     println!("{} of {}", progress.done, progress.total);
/// }
/// # Ok(()) }
/// ```
///
/// Dropping it stops the workers after the files they are reading.
pub struct TagReading {
    results: Option<mpsc::Receiver<(Job, Outcome)>>,
    workers: Vec<JoinHandle<()>>,
    stop: Arc<AtomicBool>,
    progress: TagProgress,
}

impl TagReading {
    /// Lists the Songs to read and starts the workers.
    pub fn start(library: &Library) -> Result<Self, ScanError> {
        let threads = std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .clamp(2, 8);
        Self::start_with(library, Arc::new(LocalFiles), threads)
    }

    pub(crate) fn start_with(
        library: &Library,
        reader: Arc<dyn FileReader>,
        threads: usize,
    ) -> Result<Self, ScanError> {
        if library.is_read_only() {
            return Err(ScanError::ReadOnly);
        }
        let (jobs, cloud_only) = pending(library)?;
        let progress = TagProgress {
            total: jobs.len(),
            cloud_only,
            ..TagProgress::default()
        };
        let threads = threads.clamp(1, jobs.len().max(1));
        let jobs = Arc::new(Mutex::new(jobs.into_iter()));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::sync_channel(MAX_BATCH * 2);
        let workers = if progress.total == 0 {
            Vec::new()
        } else {
            (0..threads)
                .map(|i| {
                    let (jobs, stop, tx) = (Arc::clone(&jobs), Arc::clone(&stop), tx.clone());
                    let reader = Arc::clone(&reader);
                    std::thread::Builder::new()
                        .name(format!("tag-reader-{i}"))
                        .spawn(move || work(&*reader, &jobs, &stop, &tx))
                        .map_err(|e| ScanError::Workers(e.to_string()))
                })
                .collect::<Result<_, _>>()?
        };
        Ok(Self {
            results: Some(rx),
            workers,
            stop,
            progress,
        })
    }

    pub fn progress(&self) -> &TagProgress {
        &self.progress
    }

    /// Waits for the next results. Returns `None` once every worker has finished.
    /// Doesn't need the Library, so the caller can let others use it meanwhile.
    pub fn next_batch(&mut self) -> Option<TagBatch> {
        let results = self.results.as_ref()?;
        let first = results.recv().ok()?;
        let mut batch = vec![first];
        let deadline = Instant::now() + BATCH_WINDOW;
        while batch.len() < MAX_BATCH {
            let left = deadline.saturating_duration_since(Instant::now());
            match results.recv_timeout(left) {
                Ok(result) => batch.push(result),
                Err(_) => break,
            }
        }
        Some(TagBatch(batch))
    }

    /// Writes a batch into the working copy in one transaction and returns the
    /// progress so far.
    pub fn record(
        &mut self,
        library: &Library,
        batch: TagBatch,
    ) -> Result<&TagProgress, ScanError> {
        record(library, &batch.0)?;
        for (job, outcome) in &batch.0 {
            self.progress.done += 1;
            match outcome {
                Outcome::Read(..) => self.progress.read += 1,
                Outcome::Unimportable { reason, .. } => {
                    log::debug!("unimportable: {}: {reason}", job.path.display());
                    self.progress.unimportable += 1;
                }
                Outcome::Deferred => self.progress.deferred += 1,
                Outcome::Failed(e) => {
                    // The path only at Debug: the log file is for sharing (#168).
                    log::warn!("couldn't read a file's Tags: {e}");
                    log::debug!("couldn't read {}: {e}", job.path.display());
                    self.progress.failed += 1;
                }
            }
        }
        Ok(&self.progress)
    }
}

impl Drop for TagReading {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Workers blocked on a full channel give up once it is gone.
        self.results = None;
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

/// Reads the Tags of every pending local Song, recording results as they arrive and
/// calling `on_progress` after each batch (and once at the start).
pub fn read_tags(
    library: &Library,
    mut on_progress: impl FnMut(&TagProgress),
) -> Result<TagProgress, ScanError> {
    let reading = TagReading::start(library)?;
    run(library, reading, &mut on_progress)
}

pub(crate) fn run(
    library: &Library,
    mut reading: TagReading,
    on_progress: &mut dyn FnMut(&TagProgress),
) -> Result<TagProgress, ScanError> {
    on_progress(reading.progress());
    while let Some(batch) = reading.next_batch() {
        on_progress(reading.record(library, batch)?);
    }
    Ok(reading.progress.clone())
}

/// One worker thread: forbid downloads, then read jobs until there are none left.
fn work(
    reader: &dyn FileReader,
    jobs: &Mutex<std::vec::IntoIter<Job>>,
    stop: &AtomicBool,
    results: &mpsc::SyncSender<(Job, Outcome)>,
) {
    let _guard = match reader.forbid_downloads() {
        Ok(guard) => guard,
        Err(e) => {
            // Reading without the guard could download cloud-only files. Never.
            log::error!("couldn't forbid downloads on a tag reader; it reads nothing: {e}");
            return;
        }
    };
    while !stop.load(Ordering::Relaxed) {
        let Some(job) = jobs.lock().unwrap_or_else(|e| e.into_inner()).next() else {
            return;
        };
        let outcome = reader.read(&job.path);
        if results.send((job, outcome)).is_err() {
            return;
        }
    }
}

/// The Songs to read, in path order so Albums fill in together, and how many
/// cloud-only Songs are waiting.
fn pending(library: &Library) -> Result<(Vec<Job>, usize), ScanError> {
    let conn = library.conn();
    let root = library.root_folder();
    let mut stmt = conn.prepare(
        "SELECT id, rel_path, size, mtime, is_cloud_only FROM song
         WHERE root_folder_id = (SELECT min(id) FROM root_folder)
           AND status IN ('present', 'unimportable')
           AND tags_state IN ('pending', 'stale')
         ORDER BY rel_path",
    )?;
    let mut jobs = Vec::new();
    let mut cloud_only = 0;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, Vec<u8>>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<i64>>(2)?,
            r.get::<_, Option<i64>>(3)?,
            r.get::<_, bool>(4)?,
        ))
    })?;
    for row in rows {
        let (song_id, rel_path, size, mtime, is_cloud_only) = row?;
        if is_cloud_only {
            cloud_only += 1;
            continue;
        }
        jobs.push(Job {
            song_id,
            path: absolute(root, &rel_path),
            size,
            mtime,
        });
    }
    Ok((jobs, cloud_only))
}

/// Joins component by component: Windows verbatim (`\\?\`) paths don't accept `/`.
pub(super) fn absolute(root: &Path, rel_path: &str) -> PathBuf {
    rel_path
        .split('/')
        .filter(|c| !c.is_empty())
        .fold(root.to_owned(), |path, c| path.join(c))
}

pub(super) fn record(library: &Library, results: &[(Job, Outcome)]) -> Result<(), ScanError> {
    let tx = library.conn().unchecked_transaction()?;
    {
        // Only if the file is still the one that was read, and not Missing meanwhile.
        const SAME_FILE: &str = "id = ?1 AND size IS ?2 AND mtime IS ?3
                                 AND status IN ('present', 'unimportable')";
        let mut read = tx.prepare_cached(&format!(
            "UPDATE song SET
                 status = ?18, tags_state = 'read', is_cloud_only = 0,
                 codec = ?4, sample_rate = ?5, bit_depth = ?6, channels = ?7,
                 duration_ms = ?8, id3_version = ?9,
                 title = ?10, album = ?11, album_artist = ?12, year = ?13,
                 track_no = ?14, disc_no = ?15, is_compilation = ?16, isrc = ?17,
                 audio_key = ?19, audio_key_version = ?20,
                 unimportable_cause = ?21, unimportable_detail = ?22
             WHERE {SAME_FILE}"
        ))?;
        let mut unimportable = tx.prepare_cached(&format!(
            "UPDATE song SET
                 status = 'unimportable', tags_state = 'read', is_cloud_only = 0,
                 codec = NULL, sample_rate = NULL, bit_depth = NULL, channels = NULL,
                 duration_ms = NULL, id3_version = NULL,
                 title = NULL, album = NULL, album_artist = NULL, year = NULL,
                 track_no = NULL, disc_no = NULL, is_compilation = 0, isrc = NULL,
                 unimportable_cause = ?4, unimportable_detail = ?5
             WHERE {SAME_FILE}"
        ))?;
        let mut deferred = tx.prepare_cached("UPDATE song SET is_cloud_only = 1 WHERE id = ?1")?;
        let mut clear_tags = tx.prepare_cached("DELETE FROM tag WHERE song_id = ?1")?;
        // Songs whose tag cache changed, to re-derive their Facets and Albums.
        let mut changed_songs = Vec::new();

        let mut keyed = Vec::new();
        for (job, outcome) in results {
            let (status, tags, key, why) = match outcome {
                Outcome::Read(tags, key) => ("present", tags, key.as_ref(), None),
                Outcome::Unimportable {
                    tags: Some(tags),
                    reason,
                } => ("unimportable", tags, None, Some(reason)),
                Outcome::Unimportable { tags: None, reason } => {
                    let changed = unimportable.execute(params![
                        job.song_id,
                        job.size,
                        job.mtime,
                        reason.cause.as_str(),
                        reason.detail,
                    ])?;
                    if changed > 0 {
                        clear_tags.execute([&job.song_id])?;
                        changed_songs.push(job.song_id.clone());
                    }
                    continue;
                }
                Outcome::Deferred => {
                    deferred.execute([&job.song_id])?;
                    continue;
                }
                Outcome::Failed(_) => continue,
            };
            let p = &tags.properties;
            let f = tags.song_fields();
            let changed = read.execute(params![
                job.song_id,
                job.size,
                job.mtime,
                p.codec,
                p.sample_rate,
                p.bit_depth,
                p.channels,
                p.duration_ms
                    .map(|ms| i64::try_from(ms).unwrap_or(i64::MAX)),
                p.id3_version,
                f.title,
                f.album,
                f.album_artist,
                f.year,
                f.track_no,
                f.disc_no,
                f.is_compilation,
                f.isrc,
                status,
                key.map(|k| k.as_bytes().as_slice()),
                key.map(|_| AUDIO_KEY_VERSION),
                why.map(|w| w.cause.as_str()),
                why.map(|w| w.detail.as_str()),
            ])?;
            if changed == 0 {
                continue;
            }
            if key.is_some() {
                keyed.push(job.song_id.clone());
            }
            // Tags win: the cache is replaced, never merged.
            store_tag_rows(&tx, &job.song_id, tags)?;
            changed_songs.push(job.song_id.clone());
        }
        // Songs keyed only now may be Missing Songs' files under a new name. A Song
        // folded into the Missing one is gone; the one it was folded into now has its
        // Tags, so its Facets and Album are derived too.
        let relinked = matching::relink_by_audio_key(&tx, &keyed)?;
        changed_songs.extend(relinked);
        crate::facets::derive_songs(&tx, &changed_songs)?;
        crate::recordings::regroup_songs(&tx, &changed_songs)?;
    }
    tx.commit()?;
    Ok(())
}

/// Replaces a Song's tag cache with `tags`.
fn store_tag_rows(conn: &Connection, song_id: &[u8], tags: &FileTags) -> rusqlite::Result<()> {
    conn.prepare_cached("DELETE FROM tag WHERE song_id = ?1")?
        .execute([song_id])?;
    let mut insert_tag = conn.prepare_cached(
        "INSERT INTO tag (song_id, field, ord, value, native_multi)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    let mut ords = std::collections::HashMap::<&str, i64>::new();
    for v in &tags.values {
        let ord = ords.entry(&v.field).or_default();
        let native_multi = tags.get(&v.field).nth(1).is_some();
        insert_tag.execute(params![song_id, v.field, *ord, v.value, native_multi])?;
        *ord += 1;
    }
    Ok(())
}

/// Records the Tags the tag editor just wrote to a Song's file, inside the caller's
/// transaction, as reading the file would: the file's new size and modified time (so
/// the watcher and the next scan find nothing to re-read), its audio properties, the
/// `song` columns and the tag cache. Then its Facets, Album and search document
/// ([`crate::facets::derive_songs`]) and its Recording
/// ([`crate::recordings::regroup_songs`]) are derived again.
pub(crate) fn record_written(
    conn: &Connection,
    root: &Path,
    song_id: &[u8],
    rel_path: &str,
    tags: &FileTags,
    key: AudioKey,
) -> rusqlite::Result<()> {
    match super::walk::stat(root, rel_path) {
        Ok(super::walk::Stat::File(file)) => {
            conn.prepare_cached("UPDATE song SET size = ?2, mtime = ?3 WHERE id = ?1")?
                .execute(params![
                    song_id,
                    i64::try_from(file.size).unwrap_or(i64::MAX),
                    file.mtime_ms
                ])?;
        }
        // Then the watcher or the next scan finds it changed and reads it again.
        Ok(_) => log::debug!("{rel_path} isn't a file after its Tags were written"),
        Err(e) => log::debug!("couldn't look at {rel_path} after writing its Tags: {e}"),
    }
    let p = &tags.properties;
    let f = tags.song_fields();
    conn.prepare_cached(
        "UPDATE song SET
             tags_state = 'read', is_cloud_only = 0,
             codec = ?2, sample_rate = ?3, bit_depth = ?4, channels = ?5,
             duration_ms = ?6, id3_version = ?7,
             title = ?8, album = ?9, album_artist = ?10, year = ?11,
             track_no = ?12, disc_no = ?13, is_compilation = ?14, isrc = ?15,
             audio_key = ?16, audio_key_version = ?17
         WHERE id = ?1",
    )?
    .execute(params![
        song_id,
        p.codec,
        p.sample_rate,
        p.bit_depth,
        p.channels,
        p.duration_ms
            .map(|ms| i64::try_from(ms).unwrap_or(i64::MAX)),
        p.id3_version,
        f.title,
        f.album,
        f.album_artist,
        f.year,
        f.track_no,
        f.disc_no,
        f.is_compilation,
        f.isrc,
        key.as_bytes().as_slice(),
        AUDIO_KEY_VERSION,
    ])?;
    store_tag_rows(conn, song_id, tags)?;
    let ids = [song_id.to_vec()];
    crate::facets::derive_songs(conn, &ids)?;
    crate::recordings::regroup_songs(conn, &ids)
}

#[cfg(test)]
mod tests;
