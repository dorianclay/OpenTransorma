//! The Housekeeping Crate's fixes for an imported playlist file that changed on disk
//! (docs/spec/housekeeping-crate.md): **Re-import** replaces the Playlist's entries with
//! the file's, and **Keep mine** takes the file as it is now as the imported version, so
//! it is only flagged again when it changes again. Both clear `changed_at`.
//!
//! These are user actions, so unlike a scan they read the file even if that downloads
//! it (a playlist file is small).

use std::path::Path;

use rusqlite::{OptionalExtension, Transaction, params};

use super::resolve::Context;
use super::{UnresolvedEntry, content_hash, on_disk, parse, song_index};
use crate::scan::walk::system_time_ms;

/// What a re-import put in the Playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reimported {
    /// Entries that became Playlist entries.
    pub entries: usize,
    /// Entries that matched no Song.
    pub unresolved: Vec<UnresolvedEntry>,
}

/// A playlist file as it is on disk now: its size, modified time and contents.
pub(crate) struct OnDisk {
    size: i64,
    mtime: i64,
    bytes: Vec<u8>,
}

/// Reads the playlist file at `rel_path` (root-relative).
pub(crate) fn read_playlist_file(root: &Path, rel_path: &str) -> std::io::Result<OnDisk> {
    let path = on_disk(root, rel_path);
    let meta = std::fs::metadata(&path)?;
    let bytes = std::fs::read(&path)?;
    Ok(OnDisk {
        size: i64::try_from(meta.len()).unwrap_or(i64::MAX),
        mtime: meta.modified().map(system_time_ms).unwrap_or(0),
        bytes,
    })
}

/// Replaces the entries of the Playlist imported from `import_id` with the file's,
/// records the file as imported now, and replaces its unresolved entries. `None` if the
/// import is unknown or its Playlist was deleted.
pub(crate) fn reimport(
    tx: &Transaction<'_>,
    root: &Path,
    import_id: i64,
    file: &OnDisk,
    now: i64,
) -> rusqlite::Result<Option<Reimported>> {
    let row: Option<(i64, String, Option<Vec<u8>>)> = tx
        .query_row(
            "SELECT root_folder_id, rel_path, playlist_id FROM playlist_import WHERE id = ?1",
            [import_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((root_folder_id, rel_path, Some(playlist_id))) = row else {
        return Ok(None);
    };
    let songs = song_index(tx, root_folder_id)?;
    let context = Context::new(&rel_path, root);
    let mut song_ids = Vec::new();
    let mut unresolved = Vec::new();
    for (ord, entry) in parse::entries(&parse::decode(&file.bytes))
        .into_iter()
        .enumerate()
    {
        match context.resolve(&entry, &songs) {
            Some(id) => song_ids.push(id.to_vec()),
            None => unresolved.push(UnresolvedEntry { ord, entry }),
        }
    }

    tx.execute(
        "DELETE FROM playlist_entry WHERE playlist_id = ?1",
        [&playlist_id],
    )?;
    {
        let mut insert = tx.prepare_cached(
            "INSERT INTO playlist_entry (playlist_id, ord, song_id) VALUES (?1, ?2, ?3)",
        )?;
        for (ord, song_id) in song_ids.iter().enumerate() {
            insert.execute(params![playlist_id, ord as i64, song_id])?;
        }
    }
    // The saved hand order was of the entries just replaced.
    tx.execute(
        "UPDATE playlist SET previous_order = NULL WHERE id = ?1",
        [&playlist_id],
    )?;
    tx.execute(
        "UPDATE playlist_import
         SET size = ?2, mtime = ?3, content_hash = ?4, imported_at = ?5, changed_at = NULL
         WHERE id = ?1",
        params![
            import_id,
            file.size,
            file.mtime,
            content_hash(&file.bytes),
            now
        ],
    )?;
    tx.execute(
        "DELETE FROM playlist_import_unresolved WHERE import_id = ?1",
        [import_id],
    )?;
    {
        let mut insert = tx.prepare_cached(
            "INSERT INTO playlist_import_unresolved (import_id, ord, entry) VALUES (?1, ?2, ?3)",
        )?;
        for u in &unresolved {
            insert.execute(params![import_id, u.ord as i64, u.entry])?;
        }
    }
    Ok(Some(Reimported {
        entries: song_ids.len(),
        unresolved,
    }))
}

/// Keeps the Playlist as it is: the file as it is now (`file`, or as last recorded if
/// it can't be read) becomes the imported version. Returns false if the import is
/// unknown.
pub(crate) fn keep_mine(
    tx: &Transaction<'_>,
    import_id: i64,
    file: Option<&OnDisk>,
) -> rusqlite::Result<bool> {
    let changed = match file {
        Some(file) => tx.execute(
            "UPDATE playlist_import SET size = ?2, mtime = ?3, content_hash = ?4, changed_at = NULL
             WHERE id = ?1",
            params![import_id, file.size, file.mtime, content_hash(&file.bytes)],
        )?,
        None => tx.execute(
            "UPDATE playlist_import SET changed_at = NULL WHERE id = ?1",
            [import_id],
        )?,
    };
    Ok(changed > 0)
}
