//! This device's cache of waveforms: `<app-data>/waveforms/waveforms.db`, for every
//! Library on it, found by audio key so Tag edits and moves don't matter.
//!
//! **Its size.** A row never leaves: once there are [`MAX_SONGS`], a new waveform is
//! written over the one played longest ago. Every waveform is the same size, so the file
//! stops growing there, with nothing to compact.
//!
//! **Its safety.** It can always be computed again, so nothing here is an error to the
//! caller: a problem is logged and counts as "not in the cache". A damaged file is
//! replaced. The database is opened for each use, so the folder can be deleted at any
//! time, and other running copies of the app share it through SQLite's own locks.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OptionalExtension, TransactionBehavior, params};

use super::{ANALYSIS_VERSION, Waveform};
use crate::app_data::AppData;
use crate::audio_key::{AUDIO_KEY_VERSION, AudioKey};

/// The most the cache may take on disk, with everything SQLite adds.
pub const MAX_BYTES: u64 = 10_000_000;
/// How many waveforms fit: each takes a page and a half of 4,096 bytes. The rest of
/// [`MAX_BYTES`] is for the index and the journal of a change under way.
const MAX_SONGS: i64 = 1_550;

pub struct WaveformCache {
    folder: PathBuf,
    max_songs: i64,
}

impl WaveformCache {
    /// This device's cache. Nothing is created until a waveform is kept.
    pub fn new(app: &AppData) -> Self {
        Self {
            folder: app.dir().join("waveforms"),
            max_songs: MAX_SONGS,
        }
    }

    #[cfg(test)]
    pub(super) fn holding(app: &AppData, max_songs: i64) -> Self {
        Self {
            max_songs,
            ..Self::new(app)
        }
    }

    /// The waveform kept for this audio, if there is one from this version of the
    /// analysis. It now counts as played at `now_ms`.
    pub(super) fn get(&self, key: AudioKey, now_ms: i64) -> Option<Waveform> {
        if !self.file().exists() {
            return None;
        }
        self.using(|db| {
            let found: Option<(i64, Vec<u8>)> = db
                .query_row(
                    "SELECT id, points FROM waveform
                     WHERE audio_key = ?1 AND audio_key_version = ?2 AND analysis_version = ?3",
                    params![key.as_bytes(), AUDIO_KEY_VERSION, ANALYSIS_VERSION],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((id, points)) = found else {
                return Ok(None);
            };
            // Failing that, it only goes a little sooner.
            if let Err(e) = db.execute(
                "UPDATE waveform SET played_at = ?2 WHERE id = ?1",
                params![id, now_ms],
            ) {
                log::info!("couldn't note that a waveform was used: {e}");
            }
            Ok(Waveform::from_bytes(points))
        })
        .flatten()
    }

    /// Keeps a waveform, in place of the one played longest ago if the cache is full.
    pub(super) fn put(&self, key: AudioKey, waveform: &Waveform, now_ms: i64) {
        self.using(|db| {
            // Locked from the start: another copy of the app may be adding one too.
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let same: Option<i64> = tx
                .query_row(
                    "SELECT id FROM waveform
                     WHERE audio_key = ?1 AND audio_key_version = ?2 AND analysis_version = ?3",
                    params![key.as_bytes(), AUDIO_KEY_VERSION, ANALYSIS_VERSION],
                    |r| r.get(0),
                )
                .optional()?;
            let kept: i64 = tx.query_row("SELECT count(*) FROM waveform", [], |r| r.get(0))?;
            let replaced = match same {
                None if kept >= self.max_songs => Some(tx.query_row(
                    "SELECT id FROM waveform ORDER BY played_at, id LIMIT 1",
                    [],
                    |r| r.get(0),
                )?),
                same => same,
            };
            // With no id, SQLite gives the row a new one.
            tx.execute(
                "INSERT INTO waveform (id, audio_key, audio_key_version, analysis_version,
                                       played_at, points)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (id) DO UPDATE SET
                     audio_key = excluded.audio_key,
                     audio_key_version = excluded.audio_key_version,
                     analysis_version = excluded.analysis_version,
                     played_at = excluded.played_at,
                     points = excluded.points",
                params![
                    replaced,
                    key.as_bytes(),
                    AUDIO_KEY_VERSION,
                    ANALYSIS_VERSION,
                    now_ms,
                    waveform.as_bytes()
                ],
            )?;
            tx.commit()
        });
    }

    pub(super) fn file(&self) -> PathBuf {
        self.folder.join("waveforms.db")
    }

    /// Runs `act` on the database, starting it again (once) if it is damaged.
    fn using<R>(&self, act: impl Fn(&mut Connection) -> rusqlite::Result<R>) -> Option<R> {
        // Never by this version of the app, but nothing here would make it smaller.
        if std::fs::metadata(self.file()).is_ok_and(|m| m.len() > MAX_BYTES) {
            self.delete();
        }
        let attempt = || {
            let mut db = open(&self.folder, &self.file())?;
            act(&mut db)
        };
        let result = attempt().or_else(|e| {
            if !is_damage(&e) {
                return Err(e);
            }
            log::info!("starting the waveform cache again: {e}");
            self.delete();
            attempt()
        });
        match result {
            Ok(result) => Some(result),
            Err(e) => {
                log::warn!("couldn't use the waveform cache: {e}");
                None
            }
        }
    }

    fn delete(&self) {
        let file = self.file();
        for ending in ["", "-journal", "-wal", "-shm"] {
            let mut path = file.clone().into_os_string();
            path.push(ending);
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    log::warn!("couldn't delete a damaged waveform cache: {e}");
                }
                _ => {}
            }
        }
    }
}

fn open(folder: &Path, file: &Path) -> rusqlite::Result<Connection> {
    if let Err(e) = std::fs::create_dir_all(folder) {
        log::warn!("couldn't create the waveform cache's folder: {e}");
    }
    let db = Connection::open(file)?;
    db.busy_timeout(Duration::from_secs(5))?;
    // A write-ahead log could itself grow to megabytes; a rollback journal holds only the
    // few pages one change touches, and goes when it is done.
    db.execute_batch(
        "PRAGMA page_size = 4096;
         PRAGMA journal_mode = DELETE;
         CREATE TABLE IF NOT EXISTS waveform (
             id                INTEGER PRIMARY KEY,
             audio_key         BLOB    NOT NULL,
             audio_key_version INTEGER NOT NULL,
             analysis_version  INTEGER NOT NULL,
             played_at         INTEGER NOT NULL,
             points            BLOB    NOT NULL,
             UNIQUE (audio_key, audio_key_version, analysis_version)
         );",
    )?;
    Ok(db)
}

/// Whether the file can't be used as it is: damaged, not a database, or not laid out as
/// this app expects. Not that it is busy or can't be written now.
fn is_damage(e: &rusqlite::Error) -> bool {
    match e {
        rusqlite::Error::SqliteFailure(e, _) | rusqlite::Error::SqlInputError { error: e, .. } => {
            matches!(
                e.code,
                // `Unknown` is SQLite's plain "SQL error": a table or column isn't there.
                ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase | ErrorCode::Unknown
            )
        }
        rusqlite::Error::InvalidColumnType(..) => true,
        _ => false,
    }
}
