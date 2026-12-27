//! The Plays waiting to be sent to Last.fm: `<app-data>/lastfm/waiting.db`, this device's
//! alone and for every Library on it. A database rather than a text file, so a Play is
//! added and removed whole whatever interrupts it, from any thread.
//!
//! Every row carries the [`Connection`](super::Connection) it was kept for, and only that
//! connection's are ever read, so one account's Plays can't go to another even if dropping
//! them was interrupted.

use std::path::PathBuf;
use std::time::Duration;

use rusqlite::{Connection as Db, OptionalExtension, params};
use uuid::Uuid;

use super::{LastfmError, Track};
use crate::app_data::AppData;

/// Last.fm refuses Plays older than this, by when they started.
pub const MAX_AGE_MS: i64 = 14 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingPlay {
    /// The Play's own id.
    pub id: Uuid,
    /// Unix milliseconds.
    pub started_at: i64,
    pub track: Track,
    /// How often it was put off by itself.
    pub tries: u32,
}

pub struct Waiting {
    db: Db,
}

pub(crate) fn folder(app: &AppData) -> PathBuf {
    app.dir().join("lastfm")
}

fn file(app: &AppData) -> PathBuf {
    folder(app).join("waiting.db")
}

impl Waiting {
    /// Opens (creating) this device's waiting Plays.
    pub fn open(app: &AppData) -> Result<Self, LastfmError> {
        std::fs::create_dir_all(folder(app))?;
        let db = Db::open(file(app))?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS waiting_play (
                 id           BLOB    NOT NULL PRIMARY KEY,
                 connection   BLOB    NOT NULL,
                 started_at   INTEGER NOT NULL,
                 artist       TEXT    NOT NULL,
                 title        TEXT    NOT NULL,
                 album        TEXT,
                 album_artist TEXT,
                 duration_s   INTEGER,
                 tries        INTEGER NOT NULL DEFAULT 0,
                 not_before   INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS connection_state (
                 connection   BLOB    NOT NULL PRIMARY KEY,
                 last_sent_at INTEGER,
                 hold_until   INTEGER
             );",
        )?;
        Ok(Self { db })
    }

    pub(super) fn add(
        &self,
        connection: Uuid,
        id: Uuid,
        started_at: i64,
        track: &Track,
    ) -> Result<(), LastfmError> {
        self.db.execute(
            "INSERT OR IGNORE INTO waiting_play (id, connection, started_at, artist, title,
                                                 album, album_artist, duration_s)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id.as_bytes(),
                connection.as_bytes(),
                started_at,
                track.artist,
                track.title,
                track.album,
                track.album_artist,
                track.duration_s.map(|s| s as i64)
            ],
        )?;
        Ok(())
    }

    /// How many are waiting, not counting those too old to be sent.
    pub fn count(&self, connection: Uuid, now_ms: i64) -> Result<u64, LastfmError> {
        let count: i64 = self.db.query_row(
            "SELECT count(*) FROM waiting_play WHERE connection = ?1 AND started_at >= ?2",
            params![connection.as_bytes(), now_ms - MAX_AGE_MS],
            |r| r.get(0),
        )?;
        Ok(count as u64)
    }

    /// The Plays to send now: up to `limit`, oldest first. One that was put off goes by
    /// itself, once the others are through, so it can't hold them up again.
    pub(super) fn due(
        &self,
        connection: Uuid,
        now_ms: i64,
        limit: usize,
    ) -> Result<Vec<WaitingPlay>, LastfmError> {
        let mut stmt = self.db.prepare(
            "SELECT id, started_at, artist, title, album, album_artist, duration_s, tries
             FROM waiting_play WHERE connection = ?1 AND not_before <= ?2
             ORDER BY tries > 0, started_at, id LIMIT ?3",
        )?;
        let mut plays: Vec<WaitingPlay> = stmt
            .query_map(params![connection.as_bytes(), now_ms, limit as i64], |r| {
                Ok(WaitingPlay {
                    id: Uuid::from_bytes(r.get(0)?),
                    started_at: r.get(1)?,
                    track: Track {
                        artist: r.get(2)?,
                        title: r.get(3)?,
                        album: r.get(4)?,
                        album_artist: r.get(5)?,
                        duration_s: r.get::<_, Option<i64>>(6)?.map(|s| s as u64),
                    },
                    tries: r.get(7)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        let fresh = plays.iter().take_while(|p| p.tries == 0).count();
        plays.truncate(fresh.max(1));
        Ok(plays)
    }

    /// When the next Play that was put off may be sent.
    pub(super) fn next_due(&self, connection: Uuid) -> Result<Option<i64>, LastfmError> {
        Ok(self.db.query_row(
            "SELECT min(not_before) FROM waiting_play WHERE connection = ?1",
            [connection.as_bytes()],
            |r| r.get(0),
        )?)
    }

    /// Takes Plays off the list: Last.fm has them, or never will. `sent_at` when it
    /// accepted any.
    pub(super) fn done(
        &mut self,
        connection: Uuid,
        ids: &[Uuid],
        sent_at: Option<i64>,
    ) -> Result<(), LastfmError> {
        let tx = self.db.transaction()?;
        for id in ids {
            tx.execute("DELETE FROM waiting_play WHERE id = ?1", [id.as_bytes()])?;
        }
        if let Some(at) = sent_at {
            tx.execute(
                "INSERT INTO connection_state (connection, last_sent_at) VALUES (?1, ?2)
                 ON CONFLICT (connection) DO UPDATE SET last_sent_at = excluded.last_sent_at",
                params![connection.as_bytes(), at],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Puts one Play off by itself.
    pub(super) fn put_off(&self, id: Uuid, until: i64) -> Result<(), LastfmError> {
        self.db.execute(
            "UPDATE waiting_play SET not_before = ?2, tries = tries + 1 WHERE id = ?1",
            params![id.as_bytes(), until],
        )?;
        Ok(())
    }

    /// Holds every Play back (the daily limit), across restarts.
    pub(super) fn hold(&self, connection: Uuid, until: i64) -> Result<(), LastfmError> {
        self.db.execute(
            "INSERT INTO connection_state (connection, hold_until) VALUES (?1, ?2)
             ON CONFLICT (connection) DO UPDATE SET hold_until = excluded.hold_until",
            params![connection.as_bytes(), until],
        )?;
        Ok(())
    }

    pub(super) fn hold_until(&self, connection: Uuid) -> Result<Option<i64>, LastfmError> {
        Ok(self.state(connection, "hold_until")?)
    }

    pub fn last_sent_at(&self, connection: Uuid) -> Result<Option<i64>, LastfmError> {
        Ok(self.state(connection, "last_sent_at")?)
    }

    fn state(&self, connection: Uuid, column: &str) -> rusqlite::Result<Option<i64>> {
        self.db
            .query_row(
                &format!("SELECT {column} FROM connection_state WHERE connection = ?1"),
                [connection.as_bytes()],
                |r| r.get(0),
            )
            .optional()
            .map(Option::flatten)
    }

    /// Gives up the Plays Last.fm would refuse for their age.
    pub(super) fn expire(&self, now_ms: i64) -> Result<(), LastfmError> {
        let given_up = self.db.execute(
            "DELETE FROM waiting_play WHERE started_at < ?1",
            [now_ms - MAX_AGE_MS],
        )?;
        if given_up > 0 {
            log::info!("gave up {given_up} Plays too old for Last.fm");
        }
        Ok(())
    }

    /// Drops every Play kept for another connection (every one, for `None`).
    pub fn keep_only(app: &AppData, connection: Option<Uuid>) -> Result<(), LastfmError> {
        if !file(app).exists() {
            return Ok(());
        }
        let mut waiting = Self::open(app)?;
        let connection = connection.as_ref().map(Uuid::as_bytes);
        let tx = waiting.db.transaction()?;
        // `IS NOT` also holds for every row when there is no connection to keep.
        tx.execute(
            "DELETE FROM waiting_play WHERE connection IS NOT ?1",
            [connection],
        )?;
        tx.execute(
            "DELETE FROM connection_state WHERE connection IS NOT ?1",
            [connection],
        )?;
        tx.commit()?;
        Ok(())
    }
}
