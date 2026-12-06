//! Re-checking the paths the file watcher reported (docs/spec/scanning.md, "Staying in
//! step").
//!
//! The common case, another tool such as Mp3tag rewriting a file, is settled here
//! cheaply: the file is looked at with `lstat` alone and its Song updated exactly as a
//! full [`scan`](super::scan) would (a changed size or modified time makes its Tags
//! `stale`, so the tag readers read it again, and Tags win). Anything that could need
//! matching (a new file, a file or folder gone, a folder appearing) is left to a full
//! scan, which [`Refresh::needs_scan`] asks for: matching moved files to Songs only
//! works with the whole Root Folder in view.

use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use uuid::Uuid;

use super::walk::{self, Stat};
use super::{FileKind, ScanError, found_at, rules};
use crate::app_data::now_ms;
use crate::library::Library;

/// What [`refresh`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Refresh {
    /// Songs whose file was looked at again and recorded.
    pub updated: usize,
    /// Of those, how many now need their Tags read (changed, or back from the cloud).
    pub to_read: usize,
    /// Something changed that only a full scan can sort out.
    pub needs_scan: bool,
}

/// Re-checks `paths` (absolute, inside the Root Folder) by metadata only, in one
/// transaction. Paths outside the Root Folder, hidden ones (such as the Library's own
/// `.opentransorma/`) and files the scan ignores are skipped.
pub fn refresh(
    library: &Library,
    device_id: Uuid,
    paths: &[PathBuf],
) -> Result<Refresh, ScanError> {
    if library.is_read_only() {
        return Err(ScanError::ReadOnly);
    }
    let root = library.root_folder().to_owned();
    let mut report = Refresh::default();
    let tx = library.conn().unchecked_transaction()?;
    let root_folder_id: i64 = tx
        .query_row("SELECT min(id) FROM root_folder", [], |r| r.get(0))
        .optional()?
        .flatten()
        .ok_or(ScanError::NoRootFolder)?;
    let device = device_id.as_bytes().as_slice();
    let now = now_ms();
    let mut seen = std::collections::HashSet::new();
    for path in paths {
        let Some(rel_path) = watched_rel_path(&root, path) else {
            continue;
        };
        if !seen.insert(rel_path.clone()) {
            continue;
        }
        let stat = match walk::stat(&root, &rel_path) {
            Ok(stat) => stat,
            Err(e) => {
                log::debug!("couldn't look at {}: {e}", path.display());
                continue;
            }
        };
        match stat {
            Stat::Skipped => {}
            Stat::File(file) if file.kind == FileKind::Playlist => report.needs_scan = true,
            Stat::File(file) => {
                let existing: Option<(Vec<u8>, Option<i64>, Option<i64>)> = tx
                    .prepare_cached(
                        "SELECT id, size, mtime FROM song
                         WHERE root_folder_id = ?1 AND rel_path = ?2
                         ORDER BY status = 'present' DESC, first_seen_at
                         LIMIT 1",
                    )?
                    .query_row(params![root_folder_id, file.rel_path], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                    })
                    .optional()?;
                let Some((id, size, mtime)) = existing else {
                    // A new file: it may be a Song that moved.
                    report.needs_scan = true;
                    continue;
                };
                found_at(&tx, &id, &file, (size, mtime), device, now)?;
                report.updated += 1;
                let to_read: bool = tx
                    .prepare_cached(
                        "SELECT tags_state IN ('pending', 'stale') AND NOT is_cloud_only
                                AND status IN ('present', 'unimportable')
                         FROM song WHERE id = ?1",
                    )?
                    .query_row([&id], |r| r.get(0))?;
                report.to_read += usize::from(to_read);
            }
            // Gone: its Songs become Missing, or moved. A folder no Song is in yet:
            // new, or renamed (its Songs are still under the old name). A folder that
            // already has Songs changed because something inside it did, and those
            // paths are reported on their own.
            Stat::Gone | Stat::Folder => {
                let in_folder = format!("{rel_path}/");
                let has_songs: bool = tx
                    .prepare_cached(
                        "SELECT EXISTS (SELECT 1 FROM song
                         WHERE root_folder_id = ?1 AND status <> 'missing'
                           AND (rel_path = ?2 OR substr(rel_path, 1, length(?3)) = ?3))",
                    )?
                    .query_row(params![root_folder_id, rel_path, in_folder], |r| r.get(0))?;
                let gone = matches!(stat, Stat::Gone);
                report.needs_scan |= gone == has_songs;
            }
        }
    }
    tx.commit()?;
    Ok(report)
}

/// `path` relative to the Root Folder, if it is inside it and the scan would look at it:
/// no hidden component (`.opentransorma/` included) and no package on the way.
fn watched_rel_path(root: &Path, path: &Path) -> Option<String> {
    let rel = crate::library::songs::relative_path(root, path)?;
    if rel.is_empty() {
        return None;
    }
    let parts: Vec<&str> = rel.split('/').collect();
    let (name, folders) = parts.split_last()?;
    if rules::is_hidden_name(name)
        || folders
            .iter()
            .any(|f| rules::is_hidden_name(f) || rules::is_package(f))
    {
        return None;
    }
    Some(rel)
}

#[cfg(test)]
mod tests;
