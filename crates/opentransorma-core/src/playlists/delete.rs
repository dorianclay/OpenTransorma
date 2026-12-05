//! Deleting Playlists and folders, with Undo.
//!
//! A deletion returns a [`Deleted`]: every row it removed or moved, as it was. The app
//! holds it while the Undo toast shows, and [`undo_delete`] puts those rows back:
//! deleted ones are inserted again, moved ones go back where they were, at their old
//! places. Songs removed from the Library in the meantime are left out, and an imported
//! Playlist is linked to its playlist file again.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::entries::{existing_songs, write_entries};
use super::{FolderId, Kind, PlaylistError, PlaylistId, folder_parent, set_order, siblings, uuid};
use crate::library::{Library, LibraryId};
use crate::queue::SongId;

/// What happens to a deleted folder's contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FolderDeletion {
    /// The default: its folders and Playlists move up into its parent (or the top
    /// level), after the ones already there.
    MoveContentsOut,
    /// It goes with everything inside it.
    DeleteEverything,
}

/// Everything a deletion changed, to undo it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deleted {
    library: LibraryId,
    /// Folders deleted or moved, as they were; parents before their children.
    folders: Vec<FolderRow>,
    /// Playlists deleted or moved, as they were.
    playlists: Vec<PlaylistRow>,
    /// The entries of the deleted Playlists.
    entries: Vec<(PlaylistId, Vec<SongId>)>,
    /// `playlist_import` rows that pointed at a deleted Playlist.
    imports: Vec<(i64, PlaylistId)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FolderRow {
    id: FolderId,
    parent: Option<FolderId>,
    name: String,
    ord: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlaylistRow {
    id: PlaylistId,
    folder: Option<FolderId>,
    name: String,
    ord: i64,
    source: String,
    kind: String,
    rules: Option<String>,
    previous_order: Option<String>,
}

fn folder_id(bytes: Option<Vec<u8>>) -> rusqlite::Result<Option<FolderId>> {
    bytes.map(uuid).transpose().map(|u| u.map(FolderId))
}

fn folder_row(conn: &Connection, id: FolderId) -> Result<FolderRow, PlaylistError> {
    conn.query_row(
        "SELECT parent_id, name, ord FROM playlist_folder WHERE id = ?1",
        [id.0.as_bytes()],
        |r| {
            Ok(FolderRow {
                id,
                parent: folder_id(r.get(0)?)?,
                name: r.get(1)?,
                ord: r.get(2)?,
            })
        },
    )
    .optional()?
    .ok_or(PlaylistError::NoFolder)
}

fn playlist_row(conn: &Connection, id: PlaylistId) -> Result<PlaylistRow, PlaylistError> {
    conn.query_row(
        "SELECT folder_id, name, ord, source, kind, rules, previous_order
         FROM playlist WHERE id = ?1",
        [id.0.as_bytes()],
        |r| {
            Ok(PlaylistRow {
                id,
                folder: folder_id(r.get(0)?)?,
                name: r.get(1)?,
                ord: r.get(2)?,
                source: r.get(3)?,
                kind: r.get(4)?,
                rules: r.get(5)?,
                previous_order: r.get(6)?,
            })
        },
    )
    .optional()?
    .ok_or(PlaylistError::NoPlaylist)
}

impl Deleted {
    fn new(library: &Library) -> Self {
        Self {
            library: library.id(),
            folders: Vec::new(),
            playlists: Vec::new(),
            entries: Vec::new(),
            imports: Vec::new(),
        }
    }

    /// Records a Playlist about to be deleted and deletes it.
    fn delete_playlist(&mut self, conn: &Connection, id: PlaylistId) -> Result<(), PlaylistError> {
        self.playlists.push(playlist_row(conn, id)?);
        let songs = {
            let mut stmt = conn.prepare_cached(
                "SELECT song_id FROM playlist_entry WHERE playlist_id = ?1 ORDER BY ord",
            )?;
            stmt.query_map([id.0.as_bytes()], |r| uuid(r.get(0)?).map(SongId))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        self.entries.push((id, songs));
        {
            let mut stmt =
                conn.prepare_cached("SELECT id FROM playlist_import WHERE playlist_id = ?1")?;
            for import in stmt.query_map([id.0.as_bytes()], |r| r.get::<_, i64>(0))? {
                self.imports.push((import?, id));
            }
        }
        conn.execute("DELETE FROM playlist WHERE id = ?1", [id.0.as_bytes()])?;
        Ok(())
    }
}

/// Deletes a Playlist. Returns what [`undo_delete`] needs to bring it back.
pub fn delete_playlist(library: &Library, id: PlaylistId) -> Result<Deleted, PlaylistError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    let mut deleted = Deleted::new(library);
    deleted.delete_playlist(&tx, id)?;
    let parent = deleted.playlists[0].folder;
    let rest = siblings(&tx, Kind::Playlist, parent)?;
    set_order(&tx, Kind::Playlist, parent, &rest)?;
    tx.commit()?;
    Ok(deleted)
}

/// Deletes a folder, moving its contents out or deleting them with it. Returns what
/// [`undo_delete`] needs to bring it all back.
pub fn delete_folder(
    library: &Library,
    id: FolderId,
    how: FolderDeletion,
) -> Result<Deleted, PlaylistError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    let mut deleted = Deleted::new(library);
    let row = folder_row(&tx, id)?;
    let parent = row.parent;
    deleted.folders.push(row);
    match how {
        FolderDeletion::MoveContentsOut => {
            for kind in [Kind::Folder, Kind::Playlist] {
                let children = siblings(&tx, kind, Some(id))?;
                for child in &children {
                    match kind {
                        Kind::Folder => deleted.folders.push(folder_row(&tx, FolderId(*child))?),
                        Kind::Playlist => deleted
                            .playlists
                            .push(playlist_row(&tx, PlaylistId(*child))?),
                    }
                }
                let mut moved = siblings(&tx, kind, parent)?;
                moved.retain(|x| *x != id.0);
                moved.extend(children);
                set_order(&tx, kind, parent, &moved)?;
            }
            tx.execute(
                "DELETE FROM playlist_folder WHERE id = ?1",
                [id.0.as_bytes()],
            )?;
        }
        FolderDeletion::DeleteEverything => {
            // Top-down, so parents are restored before their children.
            let mut i = 0;
            while i < deleted.folders.len() {
                let folder = deleted.folders[i].id;
                for child in siblings(&tx, Kind::Folder, Some(folder))? {
                    let row = folder_row(&tx, FolderId(child))?;
                    deleted.folders.push(row);
                }
                for playlist in siblings(&tx, Kind::Playlist, Some(folder))? {
                    deleted.delete_playlist(&tx, PlaylistId(playlist))?;
                }
                i += 1;
            }
            for folder in deleted.folders.iter().rev() {
                tx.execute(
                    "DELETE FROM playlist_folder WHERE id = ?1",
                    [folder.id.0.as_bytes()],
                )?;
            }
        }
    }
    let rest = siblings(&tx, Kind::Folder, parent)?;
    set_order(&tx, Kind::Folder, parent, &rest)?;
    tx.commit()?;
    Ok(deleted)
}

/// One parent's items of one kind.
type Parent = (Kind, Option<FolderId>);

/// Undoes a deletion: deleted folders and Playlists come back with their entries, and
/// moved ones go back where they were. A parent folder deleted since puts them at the
/// top level instead.
pub fn undo_delete(library: &Library, deleted: &Deleted) -> Result<(), PlaylistError> {
    library.require_read_write()?;
    if deleted.library != library.id() {
        return Err(PlaylistError::OtherLibrary);
    }
    let tx = library.conn().unchecked_transaction()?;
    // Parents whose order needs rewriting: where things are now and where they go back.
    let mut touched: HashSet<Parent> = HashSet::new();
    let mut placed: HashMap<Parent, Vec<(i64, Uuid)>> = HashMap::new();
    let exists = |conn: &Connection, f: Option<FolderId>| -> Result<bool, PlaylistError> {
        match f {
            None => Ok(true),
            Some(f) => match folder_parent(conn, f) {
                Ok(_) => Ok(true),
                Err(PlaylistError::NoFolder) => Ok(false),
                Err(e) => Err(e),
            },
        }
    };

    for folder in &deleted.folders {
        if let Ok(now) = folder_parent(&tx, folder.id) {
            touched.insert((Kind::Folder, now));
        }
        let parent = if exists(&tx, folder.parent)? {
            folder.parent
        } else {
            None
        };
        tx.execute(
            "INSERT INTO playlist_folder (id, parent_id, name, ord) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET
                 parent_id = excluded.parent_id, name = excluded.name, ord = excluded.ord",
            params![
                folder.id.0.as_bytes(),
                parent.map(|p| p.0.as_bytes().to_vec()),
                folder.name,
                folder.ord
            ],
        )?;
        touched.insert((Kind::Folder, parent));
        placed
            .entry((Kind::Folder, parent))
            .or_default()
            .push((folder.ord, folder.id.0));
    }
    for playlist in &deleted.playlists {
        let now: Option<Option<Vec<u8>>> = tx
            .query_row(
                "SELECT folder_id FROM playlist WHERE id = ?1",
                [playlist.id.0.as_bytes()],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(now) = now {
            touched.insert((Kind::Playlist, folder_id(now)?));
        }
        let folder = if exists(&tx, playlist.folder)? {
            playlist.folder
        } else {
            None
        };
        tx.execute(
            "INSERT INTO playlist (id, folder_id, name, ord, source, kind, rules, previous_order)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (id) DO UPDATE SET
                 folder_id = excluded.folder_id, name = excluded.name, ord = excluded.ord",
            params![
                playlist.id.0.as_bytes(),
                folder.map(|p| p.0.as_bytes().to_vec()),
                playlist.name,
                playlist.ord,
                playlist.source,
                playlist.kind,
                playlist.rules,
                playlist.previous_order
            ],
        )?;
        touched.insert((Kind::Playlist, folder));
        placed
            .entry((Kind::Playlist, folder))
            .or_default()
            .push((playlist.ord, playlist.id.0));
    }
    for (id, songs) in &deleted.entries {
        let songs = existing_songs(&tx, songs)?;
        write_entries(&tx, *id, &songs)?;
    }
    for (import, playlist) in &deleted.imports {
        tx.execute(
            "UPDATE playlist_import SET playlist_id = ?2 WHERE id = ?1 AND playlist_id IS NULL",
            params![import, playlist.0.as_bytes()],
        )?;
    }

    for (kind, parent) in touched {
        let mut back = placed.remove(&(kind, parent)).unwrap_or_default();
        back.sort();
        let restored: HashSet<Uuid> = back.iter().map(|(_, id)| *id).collect();
        let mut order: Vec<Uuid> = siblings(&tx, kind, parent)?
            .into_iter()
            .filter(|id| !restored.contains(id))
            .collect();
        for (ord, id) in back {
            let at = usize::try_from(ord).unwrap_or(0).min(order.len());
            order.insert(at, id);
        }
        set_order(&tx, kind, parent, &order)?;
    }
    tx.commit()?;
    Ok(())
}
