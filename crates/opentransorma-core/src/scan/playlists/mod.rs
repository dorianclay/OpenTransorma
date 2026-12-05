//! Playlist import (docs/spec/scanning.md, "Playlist import"; docs/spec/playlists.md).
//!
//! Each `.m3u`/`.m3u8` file a scan finds that wasn't imported before becomes a Playlist
//! with `source = imported:<rel_path>`, in the **Imported** Playlist folder, in
//! subfolders mirroring where the file sits in the Root Folder. Its name is the file
//! name without the extension. Entries point at Songs (see [`resolve`] for how);
//! entries that match no Song are left out of the Playlist and recorded in
//! `playlist_import_unresolved` for the Housekeeping Crate.
//!
//! Every imported file is remembered in `playlist_import` with a fingerprint (size,
//! modified time and SHA-256 of its contents), whether or not its Playlist still exists,
//! so it is imported once. When a later scan finds the file changed, `changed_at` is
//! set and the Housekeeping Crate offers Re-import / Keep mine; the Playlist itself is
//! never touched. A file whose size or modified time changed but whose contents didn't
//! just gets its fingerprint updated.
//!
//! Reading a playlist file never downloads it: a new cloud-only file is deferred until a
//! scan finds it local, and a cloud-only file whose size or modified time changed is
//! flagged as changed without being read.

mod parse;
mod reimport;
mod resolve;

use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{FileKind, ScanError, Walk, WalkProblem, forbid_downloads_on_this_thread};
use crate::library::Library;
pub(crate) use reimport::{Reimported, keep_mine, read_playlist_file, reimport};
use resolve::{Context, SongIndex};

/// The top-level Playlist folder imported playlists land in.
pub const IMPORTED_FOLDER: &str = "Imported";

/// What playlist import did during a scan.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistImportReport {
    /// Playlist files imported for the first time.
    pub imported: Vec<ImportedPlaylist>,
    /// Imported playlist files found changed on disk by this scan (root-relative). They
    /// are flagged for the Housekeeping Crate, not re-imported.
    pub changed: Vec<String>,
    /// New playlist files that are cloud-only, so not read; a later scan imports them
    /// once they are local.
    pub deferred: Vec<String>,
    /// Playlist files that couldn't be read.
    pub problems: Vec<WalkProblem>,
}

/// One playlist file imported as a Playlist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedPlaylist {
    /// The playlist file, relative to the Root Folder.
    pub rel_path: String,
    pub playlist_id: Uuid,
    /// Entries that became Playlist entries.
    pub entries: usize,
    /// Entries that matched no Song.
    pub unresolved: Vec<UnresolvedEntry>,
}

/// A playlist file entry that matched no Song.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnresolvedEntry {
    /// Position among the file's entries, counted from 0.
    pub ord: usize,
    /// The entry as written in the file.
    pub entry: String,
}

/// A `playlist_import` row: a playlist file as it was imported.
struct Imported {
    id: i64,
    size: i64,
    mtime: i64,
    content_hash: Vec<u8>,
    changed_at: Option<i64>,
}

/// Imports new playlist files from a walk and flags changed ones, in one transaction.
pub(super) fn import(
    library: &Library,
    walk: &Walk,
    now: i64,
) -> Result<PlaylistImportReport, ScanError> {
    let mut report = PlaylistImportReport::default();
    let files: Vec<_> = walk
        .files
        .iter()
        .filter(|f| f.kind == FileKind::Playlist)
        .collect();
    if files.is_empty() {
        return Ok(report);
    }
    let root = library.root_folder();
    // Reading a playlist file must never download it.
    let _guard = forbid_downloads_on_this_thread()
        .inspect_err(|e| log::warn!("couldn't forbid downloads on the scan thread: {e}"));
    let tx = library.conn().unchecked_transaction()?;
    let root_folder_id: i64 = tx
        .query_row("SELECT min(id) FROM root_folder", [], |r| r.get(0))
        .optional()?
        .flatten()
        .ok_or(ScanError::NoRootFolder)?;
    let mut songs: Option<SongIndex> = None;

    for file in files {
        let size = i64::try_from(file.size).unwrap_or(i64::MAX);
        let known = tx
            .query_row(
                "SELECT id, size, mtime, content_hash, changed_at FROM playlist_import
                 WHERE root_folder_id = ?1 AND rel_path = ?2",
                params![root_folder_id, file.rel_path],
                |r| {
                    Ok(Imported {
                        id: r.get(0)?,
                        size: r.get(1)?,
                        mtime: r.get(2)?,
                        content_hash: r.get(3)?,
                        changed_at: r.get(4)?,
                    })
                },
            )
            .optional()?;
        let path = on_disk(root, &file.rel_path);
        match known {
            None => {
                if file.cloud_only {
                    report.deferred.push(file.rel_path.clone());
                    continue;
                }
                let bytes = match std::fs::read(&path) {
                    Ok(bytes) => bytes,
                    Err(e) if super::is_download_refused(&e) => {
                        report.deferred.push(file.rel_path.clone());
                        continue;
                    }
                    Err(e) => {
                        report.problems.push(problem(path, &e));
                        continue;
                    }
                };
                // Exported by this app: its Playlist is already here.
                if parse::is_exported(&parse::decode(&bytes)) {
                    continue;
                }
                let songs = match &mut songs {
                    Some(songs) => songs,
                    None => songs.insert(song_index(&tx, root_folder_id)?),
                };
                let imported = import_file(
                    &tx,
                    root_folder_id,
                    root,
                    &file.rel_path,
                    &bytes,
                    (size, file.mtime_ms),
                    songs,
                    now,
                )?;
                report.imported.push(imported);
            }
            Some(known) if known.size == size && known.mtime == file.mtime_ms => {}
            Some(known) => {
                let id = known.id;
                let same_contents = if file.cloud_only {
                    false
                } else {
                    match std::fs::read(&path) {
                        Ok(bytes) => content_hash(&bytes) == known.content_hash,
                        Err(e) if super::is_download_refused(&e) => false,
                        Err(e) => {
                            report.problems.push(problem(path, &e));
                            continue;
                        }
                    }
                };
                if same_contents {
                    // Touched or copied, not edited: keep it as imported.
                    tx.execute(
                        "UPDATE playlist_import SET size = ?2, mtime = ?3, changed_at = NULL
                         WHERE id = ?1",
                        params![id, size, file.mtime_ms],
                    )?;
                } else if known.changed_at.is_none() {
                    tx.execute(
                        "UPDATE playlist_import SET changed_at = ?2 WHERE id = ?1",
                        params![id, now],
                    )?;
                    report.changed.push(file.rel_path.clone());
                }
            }
        }
    }
    tx.commit()?;
    Ok(report)
}

/// Creates the Playlist for one playlist file and remembers the import.
#[allow(clippy::too_many_arguments)]
fn import_file(
    tx: &Transaction<'_>,
    root_folder_id: i64,
    root: &Path,
    rel_path: &str,
    bytes: &[u8],
    (size, mtime): (i64, i64),
    songs: &SongIndex,
    now: i64,
) -> Result<ImportedPlaylist, ScanError> {
    let context = Context::new(rel_path, root);
    let mut song_ids = Vec::new();
    let mut unresolved = Vec::new();
    for (ord, entry) in parse::entries(&parse::decode(bytes))
        .into_iter()
        .enumerate()
    {
        match context.resolve(&entry, songs) {
            Some(id) => song_ids.push(id.to_vec()),
            None => unresolved.push(UnresolvedEntry { ord, entry }),
        }
    }

    let (folders, file_name) = match rel_path.rsplit_once('/') {
        Some((dir, name)) => (dir.split('/').collect(), name),
        None => (Vec::new(), rel_path),
    };
    let name = match file_name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => file_name,
    };
    let mut folder_id = folder(tx, None, IMPORTED_FOLDER)?;
    for name in folders {
        folder_id = folder(tx, Some(&folder_id), name)?;
    }

    let playlist_id = Uuid::now_v7();
    tx.execute(
        "INSERT INTO playlist (id, folder_id, name, ord, source, kind)
         VALUES (?1, ?2, ?3,
                 (SELECT coalesce(max(ord) + 1, 0) FROM playlist WHERE folder_id = ?2),
                 ?4, 'manual')",
        params![
            playlist_id.as_bytes(),
            folder_id,
            name,
            format!("imported:{rel_path}")
        ],
    )?;
    {
        let mut insert = tx.prepare_cached(
            "INSERT INTO playlist_entry (playlist_id, ord, song_id) VALUES (?1, ?2, ?3)",
        )?;
        for (ord, song_id) in song_ids.iter().enumerate() {
            insert.execute(params![playlist_id.as_bytes(), ord as i64, song_id])?;
        }
    }
    tx.execute(
        "INSERT INTO playlist_import
             (root_folder_id, rel_path, playlist_id, size, mtime, content_hash, imported_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            root_folder_id,
            rel_path,
            playlist_id.as_bytes(),
            size,
            mtime,
            content_hash(bytes),
            now
        ],
    )?;
    let import_id = tx.last_insert_rowid();
    {
        let mut insert = tx.prepare_cached(
            "INSERT INTO playlist_import_unresolved (import_id, ord, entry) VALUES (?1, ?2, ?3)",
        )?;
        for u in &unresolved {
            insert.execute(params![import_id, u.ord as i64, u.entry])?;
        }
    }
    Ok(ImportedPlaylist {
        rel_path: rel_path.to_owned(),
        playlist_id,
        entries: song_ids.len(),
        unresolved,
    })
}

/// The Playlist folder called `name` directly inside `parent` (or at the top level),
/// created at the end if there is none.
fn folder(tx: &Transaction<'_>, parent: Option<&[u8]>, name: &str) -> rusqlite::Result<Vec<u8>> {
    let existing = tx
        .query_row(
            "SELECT id FROM playlist_folder WHERE parent_id IS ?1 AND name = ?2
             ORDER BY ord LIMIT 1",
            params![parent, name],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let id = Uuid::now_v7().as_bytes().to_vec();
    tx.execute(
        "INSERT INTO playlist_folder (id, parent_id, name, ord)
         VALUES (?1, ?2, ?3,
                 (SELECT coalesce(max(ord) + 1, 0) FROM playlist_folder WHERE parent_id IS ?2))",
        params![id, parent, name],
    )?;
    Ok(id)
}

/// Every Song in the Root Folder, by path. Present Songs win over Missing ones at the
/// same path.
fn song_index(tx: &Transaction<'_>, root_folder_id: i64) -> rusqlite::Result<SongIndex> {
    let mut index = SongIndex::default();
    let mut stmt = tx.prepare(
        "SELECT rel_path, id FROM song WHERE root_folder_id = ?1
         ORDER BY status = 'present' DESC, first_seen_at",
    )?;
    let rows = stmt.query_map([root_folder_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
    })?;
    for row in rows {
        let (rel_path, id) = row?;
        index.insert(&rel_path, id);
    }
    Ok(index)
}

fn content_hash(bytes: &[u8]) -> Vec<u8> {
    Sha256::digest(bytes).to_vec()
}

/// A root-relative path on this device, joined one component at a time (Windows Root
/// Folders are `\\?\` verbatim paths, where `/` is not a separator).
fn on_disk(root: &Path, rel_path: &str) -> PathBuf {
    rel_path.split('/').fold(root.to_owned(), |p, c| p.join(c))
}

fn problem(path: PathBuf, e: &std::io::Error) -> WalkProblem {
    WalkProblem {
        path,
        message: e.to_string(),
    }
}

#[cfg(test)]
mod tests;
