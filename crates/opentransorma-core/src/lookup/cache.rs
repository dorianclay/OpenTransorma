//! This device's cache of the services' answers, so nothing is asked twice, and of the
//! cover images suggested. It lives in app-data (`<app-data>/lookup/`), never in the
//! Library Database: it is rebuildable, can be large, and isn't about any one Library.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use super::now_ms;

/// How long "not found" is believed: the services keep growing, so it is asked again
/// after this. Answers that found something are kept.
pub const NOT_FOUND_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Debug)]
pub struct LookupCache {
    conn: Mutex<Connection>,
    covers: PathBuf,
}

impl LookupCache {
    /// Opens (creating) the cache in `dir`.
    pub fn open(dir: &Path) -> Result<Self, CacheError> {
        let covers = dir.join("covers");
        std::fs::create_dir_all(&covers).map_err(|source| CacheError::Io {
            path: covers.clone(),
            source,
        })?;
        let conn = Connection::open(dir.join("cache.db"))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS answer (
                 key        TEXT    PRIMARY KEY,
                 value      TEXT,
                 fetched_at INTEGER NOT NULL
             ) WITHOUT ROWID;",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
            covers,
        })
    }

    /// A cached answer: `None` when there is none (or a "not found" that has expired),
    /// `Some(None)` for "not found", `Some(Some(json))` for an answer.
    pub(super) fn get(&self, key: &str) -> Result<Option<Option<String>>, CacheError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        let row: Option<(Option<String>, i64)> = conn
            .query_row(
                "SELECT value, fetched_at FROM answer WHERE key = ?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(match row {
            Some((None, at)) if now_ms() - at > NOT_FOUND_TTL_MS => None,
            Some((value, _)) => Some(value),
            None => None,
        })
    }

    pub(super) fn put(&self, key: &str, value: Option<&str>) -> Result<(), CacheError> {
        let conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        conn.execute(
            "INSERT OR REPLACE INTO answer (key, value, fetched_at) VALUES (?1, ?2, ?3)",
            params![key, value, now_ms()],
        )?;
        Ok(())
    }

    /// Keeps a cover image; returns its SHA-256 (hex), which names it.
    pub fn store_cover(&self, bytes: &[u8]) -> Result<String, CacheError> {
        let sha = sha256_hex(bytes);
        let path = self.covers.join(&sha);
        if !path.exists() {
            let tmp = self.covers.join(format!("{sha}.tmp"));
            let io = |source| CacheError::Io {
                path: path.clone(),
                source,
            };
            std::fs::write(&tmp, bytes).map_err(io)?;
            std::fs::rename(&tmp, &path).map_err(io)?;
        }
        Ok(sha)
    }

    /// A kept cover image, by its SHA-256. `None` if this device doesn't have it (or
    /// the name isn't a SHA-256, so it can never name another file).
    pub fn cover(&self, sha: &str) -> Option<Vec<u8>> {
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let bytes = std::fs::read(self.covers.join(sha.to_ascii_lowercase())).ok()?;
        (sha256_hex(&bytes) == sha.to_ascii_lowercase()).then_some(bytes)
    }
}

pub(super) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}
