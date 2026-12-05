//! Playlists and Playlist folders (docs/spec/playlists.md; storage in
//! docs/spec/library-database.md: `playlist_folder`, `playlist`, `playlist_entry`).
//!
//! - **The tree:** folders nest to any depth; every Playlist and folder has one parent or
//!   sits at the top level. Inside a parent, its folders come first, then its Playlists,
//!   each in their own hand order (`ord`, kept as 0, 1, 2, … by every change here).
//!   [`tree`] returns it in that **sidebar order**, which is also the order a folder is
//!   played and exported in.
//! - **Entries** ([`entries`] module): a Playlist's hand order, view-only sorting, *Apply
//!   this order* / *Restore previous order*, adding with the duplicate question,
//!   removing and moving entries.
//! - **Deleting** ([`delete`] module) returns a [`Deleted`] that [`undo_delete`] puts
//!   back, for the Undo toast.
//! - **Export** ([`export`] module) writes UTF-8 `.m3u8` files.
//! - **Covers** ([`covers`] module): the cover Songs for the Playlists tab's cards.
//!
//! Every change refuses a read-only Library ([`LibraryError::ReadOnly`]); reading and
//! exporting work either way.

pub mod covers;
mod delete;
mod entries;
mod export;

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::library::{Library, LibraryError};
use crate::queue::QueueSong;

pub use delete::{Deleted, FolderDeletion, delete_folder, delete_playlist, undo_delete};
pub use entries::{
    AddOutcome, Duplicates, PlaylistEntry, PlaylistView, Sort, SortColumn, add_songs, apply_order,
    move_entries, playlist, remove_entries, restore_order,
};
pub use export::{
    EXPORT_MARKER, export_folder_combined, export_folder_files, export_playlist, m3u8,
    relative_path,
};

/// A Playlist's id (`playlist.id`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PlaylistId(pub Uuid);

/// A Playlist folder's id (`playlist_folder.id`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FolderId(pub Uuid);

#[derive(Debug, thiserror::Error)]
pub enum PlaylistError {
    #[error("that Playlist no longer exists")]
    NoPlaylist,
    #[error("that Playlist folder no longer exists")]
    NoFolder,
    #[error("a Playlist folder can't be moved into itself or one of its own folders")]
    IntoItself,
    #[error("a name can't be empty")]
    EmptyName,
    #[error("that Undo belongs to another Library")]
    OtherLibrary,
    #[error("{path}: {source}")]
    Io {
        path: std::path::PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    Library(#[from] LibraryError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// One item of the Playlists sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Node {
    Folder {
        id: FolderId,
        name: String,
        /// Its folders, then its Playlists, in sidebar order.
        children: Vec<Node>,
    },
    Playlist {
        id: PlaylistId,
        name: String,
        /// `manual` in v1.
        kind: String,
        /// Imported from a playlist file in the Root Folder.
        imported: bool,
        /// Entries, Missing Songs included.
        songs: usize,
    },
}

/// Folders or Playlists: the two kinds of sidebar item, each ordered among its own kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Folder,
    Playlist,
}

impl Kind {
    fn table(self) -> &'static str {
        match self {
            Kind::Folder => "playlist_folder",
            Kind::Playlist => "playlist",
        }
    }

    fn parent_column(self) -> &'static str {
        match self {
            Kind::Folder => "parent_id",
            Kind::Playlist => "folder_id",
        }
    }
}

pub(crate) fn uuid(bytes: Vec<u8>) -> rusqlite::Result<Uuid> {
    Uuid::from_slice(&bytes).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Blob, e.into())
    })
}

fn blob(id: Option<FolderId>) -> Option<Vec<u8>> {
    id.map(|f| f.0.as_bytes().to_vec())
}

/// The ids directly inside `parent` (or at the top level) of one kind, in order.
pub(crate) fn siblings(
    conn: &Connection,
    kind: Kind,
    parent: Option<FolderId>,
) -> rusqlite::Result<Vec<Uuid>> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT id FROM {} WHERE {} IS ?1 ORDER BY ord, id",
        kind.table(),
        kind.parent_column()
    ))?;
    stmt.query_map([blob(parent)], |r| uuid(r.get(0)?))?
        .collect()
}

/// Writes `ids` as `parent`'s items of one kind, in this order.
pub(crate) fn set_order(
    conn: &Connection,
    kind: Kind,
    parent: Option<FolderId>,
    ids: &[Uuid],
) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare_cached(&format!(
        "UPDATE {} SET {} = ?2, ord = ?3 WHERE id = ?1",
        kind.table(),
        kind.parent_column()
    ))?;
    for (ord, id) in ids.iter().enumerate() {
        stmt.execute(params![id.as_bytes(), blob(parent), ord as i64])?;
    }
    Ok(())
}

/// The folder a Playlist is in, or `NoPlaylist`.
fn playlist_parent(conn: &Connection, id: PlaylistId) -> Result<Option<FolderId>, PlaylistError> {
    conn.query_row(
        "SELECT folder_id FROM playlist WHERE id = ?1",
        [id.0.as_bytes()],
        |r| r.get::<_, Option<Vec<u8>>>(0),
    )
    .optional()?
    .ok_or(PlaylistError::NoPlaylist)?
    .map(|b| uuid(b).map(FolderId))
    .transpose()
    .map_err(Into::into)
}

/// The folder a folder is in, or `NoFolder`.
fn folder_parent(conn: &Connection, id: FolderId) -> Result<Option<FolderId>, PlaylistError> {
    conn.query_row(
        "SELECT parent_id FROM playlist_folder WHERE id = ?1",
        [id.0.as_bytes()],
        |r| r.get::<_, Option<Vec<u8>>>(0),
    )
    .optional()?
    .ok_or(PlaylistError::NoFolder)?
    .map(|b| uuid(b).map(FolderId))
    .transpose()
    .map_err(Into::into)
}

fn check_name(name: &str) -> Result<String, PlaylistError> {
    let name = name.trim();
    if name.is_empty() {
        Err(PlaylistError::EmptyName)
    } else {
        Ok(name.to_owned())
    }
}

/// Every Playlist and folder, in sidebar order.
pub fn tree(library: &Library) -> Result<Vec<Node>, PlaylistError> {
    let conn = library.conn();
    let mut folders: HashMap<Option<Uuid>, Vec<(Uuid, String)>> = HashMap::new();
    {
        let mut stmt =
            conn.prepare("SELECT id, parent_id, name FROM playlist_folder ORDER BY ord, id")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                uuid(r.get(0)?)?,
                r.get::<_, Option<Vec<u8>>>(1)?.map(uuid).transpose()?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (id, parent, name) = row?;
            folders.entry(parent).or_default().push((id, name));
        }
    }
    let mut playlists: HashMap<Option<Uuid>, Vec<Node>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id, folder_id, name, kind, source,
                    (SELECT count(*) FROM playlist_entry WHERE playlist_id = playlist.id)
             FROM playlist ORDER BY ord, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, Option<Vec<u8>>>(1)?.map(uuid).transpose()?,
                Node::Playlist {
                    id: PlaylistId(uuid(r.get(0)?)?),
                    name: r.get(2)?,
                    kind: r.get(3)?,
                    imported: r.get::<_, String>(4)?.starts_with("imported:"),
                    songs: r.get::<_, i64>(5)? as usize,
                },
            ))
        })?;
        for row in rows {
            let (parent, node) = row?;
            playlists.entry(parent).or_default().push(node);
        }
    }

    fn build(
        parent: Option<Uuid>,
        folders: &mut HashMap<Option<Uuid>, Vec<(Uuid, String)>>,
        playlists: &mut HashMap<Option<Uuid>, Vec<Node>>,
    ) -> Vec<Node> {
        let mut nodes: Vec<Node> = folders
            .remove(&parent)
            .unwrap_or_default()
            .into_iter()
            .map(|(id, name)| Node::Folder {
                id: FolderId(id),
                name,
                children: build(Some(id), folders, playlists),
            })
            .collect();
        nodes.extend(playlists.remove(&parent).unwrap_or_default());
        nodes
    }
    Ok(build(None, &mut folders, &mut playlists))
}

/// Makes a new, empty folder at the end of `parent`'s folders (or the top level).
pub fn create_folder(
    library: &Library,
    parent: Option<FolderId>,
    name: &str,
) -> Result<FolderId, PlaylistError> {
    library.require_read_write()?;
    let name = check_name(name)?;
    let tx = library.conn().unchecked_transaction()?;
    if let Some(parent) = parent {
        folder_parent(&tx, parent)?;
    }
    let id = FolderId(Uuid::now_v7());
    let ord = siblings(&tx, Kind::Folder, parent)?.len() as i64;
    tx.execute(
        "INSERT INTO playlist_folder (id, parent_id, name, ord) VALUES (?1, ?2, ?3, ?4)",
        params![id.0.as_bytes(), blob(parent), name, ord],
    )?;
    tx.commit()?;
    Ok(id)
}

/// Makes a new manual Playlist holding `songs` (in this order; unknown ids are left
/// out) at the end of `folder`'s Playlists (or the top level). Used for **New
/// Playlist** (from nothing or from a selection) and **Save Queue as Playlist**.
pub fn create_playlist(
    library: &Library,
    folder: Option<FolderId>,
    name: &str,
    songs: &[crate::queue::SongId],
) -> Result<PlaylistId, PlaylistError> {
    library.require_read_write()?;
    let name = check_name(name)?;
    let tx = library.conn().unchecked_transaction()?;
    if let Some(folder) = folder {
        folder_parent(&tx, folder)?;
    }
    let id = PlaylistId(Uuid::now_v7());
    let ord = siblings(&tx, Kind::Playlist, folder)?.len() as i64;
    tx.execute(
        "INSERT INTO playlist (id, folder_id, name, ord, source, kind)
         VALUES (?1, ?2, ?3, ?4, 'user', 'manual')",
        params![id.0.as_bytes(), blob(folder), name, ord],
    )?;
    let songs = entries::existing_songs(&tx, songs)?;
    entries::write_entries(&tx, id, &songs)?;
    tx.commit()?;
    Ok(id)
}

pub fn rename_playlist(library: &Library, id: PlaylistId, name: &str) -> Result<(), PlaylistError> {
    library.require_read_write()?;
    let name = check_name(name)?;
    let changed = library.conn().execute(
        "UPDATE playlist SET name = ?2 WHERE id = ?1",
        params![id.0.as_bytes(), name],
    )?;
    if changed == 0 {
        return Err(PlaylistError::NoPlaylist);
    }
    Ok(())
}

pub fn rename_folder(library: &Library, id: FolderId, name: &str) -> Result<(), PlaylistError> {
    library.require_read_write()?;
    let name = check_name(name)?;
    let changed = library.conn().execute(
        "UPDATE playlist_folder SET name = ?2 WHERE id = ?1",
        params![id.0.as_bytes(), name],
    )?;
    if changed == 0 {
        return Err(PlaylistError::NoFolder);
    }
    Ok(())
}

/// Puts `id` at `index` among `parent`'s items of its kind (clamped to the end).
fn place(
    conn: &Connection,
    kind: Kind,
    id: Uuid,
    old_parent: Option<FolderId>,
    parent: Option<FolderId>,
    index: usize,
) -> rusqlite::Result<()> {
    let mut old = siblings(conn, kind, old_parent)?;
    old.retain(|x| *x != id);
    set_order(conn, kind, old_parent, &old)?;
    let mut new = siblings(conn, kind, parent)?;
    new.retain(|x| *x != id);
    new.insert(index.min(new.len()), id);
    set_order(conn, kind, parent, &new)
}

/// Moves a Playlist into `folder` (or the top level), at `index` among its Playlists.
pub fn move_playlist(
    library: &Library,
    id: PlaylistId,
    folder: Option<FolderId>,
    index: usize,
) -> Result<(), PlaylistError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    let old = playlist_parent(&tx, id)?;
    if let Some(folder) = folder {
        folder_parent(&tx, folder)?;
    }
    place(&tx, Kind::Playlist, id.0, old, folder, index)?;
    tx.commit()?;
    Ok(())
}

/// Moves a folder (with everything in it) into `parent` (or the top level), at `index`
/// among its folders. Refuses to move a folder into itself or its own subfolders.
pub fn move_folder(
    library: &Library,
    id: FolderId,
    parent: Option<FolderId>,
    index: usize,
) -> Result<(), PlaylistError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    let old = folder_parent(&tx, id)?;
    let mut up = parent;
    while let Some(folder) = up {
        if folder == id {
            return Err(PlaylistError::IntoItself);
        }
        up = folder_parent(&tx, folder)?;
    }
    place(&tx, Kind::Folder, id.0, old, parent, index)?;
    tx.commit()?;
    Ok(())
}

/// The Playlists inside `folder`, its subfolders included, in sidebar order.
pub(crate) fn playlists_in(
    conn: &Connection,
    folder: FolderId,
) -> Result<Vec<PlaylistId>, PlaylistError> {
    folder_parent(conn, folder)?;
    let mut out = Vec::new();
    fn walk(
        conn: &Connection,
        folder: FolderId,
        out: &mut Vec<PlaylistId>,
    ) -> rusqlite::Result<()> {
        for sub in siblings(conn, Kind::Folder, Some(folder))? {
            walk(conn, FolderId(sub), out)?;
        }
        out.extend(
            siblings(conn, Kind::Playlist, Some(folder))?
                .into_iter()
                .map(PlaylistId),
        );
        Ok(())
    }
    walk(conn, folder, &mut out)?;
    Ok(out)
}

/// The Songs to queue for a Playlist, in the order shown: its hand order, or `sort`.
/// Missing Songs stay in; the Queue skips them.
pub fn queue_songs(
    library: &Library,
    id: PlaylistId,
    sort: Option<Sort>,
) -> Result<Vec<QueueSong>, PlaylistError> {
    let view = playlist(library, id, sort)?;
    Ok(view
        .entries
        .into_iter()
        .map(|e| QueueSong::new(e.song.id, e.song.artist.as_deref()))
        .collect())
}

/// The Songs to queue for **Play** or **Shuffle play** on a folder: every Playlist
/// inside it, subfolders included, in sidebar order, each Song once (at its first
/// appearance).
pub fn folder_queue_songs(
    library: &Library,
    folder: FolderId,
) -> Result<Vec<QueueSong>, PlaylistError> {
    let rows = export::folder_songs(library, folder, false)?;
    Ok(rows
        .into_iter()
        .map(|s| QueueSong::new(s.id, s.artist.as_deref()))
        .collect())
}

#[cfg(test)]
mod tests;
