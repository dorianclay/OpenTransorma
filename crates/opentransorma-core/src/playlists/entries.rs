//! A Playlist's entries: hand order, view-only sorting, *Apply this order* and
//! *Restore previous order*, and adding, removing and moving entries.
//!
//! Positions are indexes into the hand order as [`playlist`] returns it unsorted. Every
//! change rewrites the Playlist's entries with `ord` 0, 1, 2, ….

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{FolderId, PlaylistError, PlaylistId, folder_parent, playlist_parent, uuid};
use crate::fold::fold;
use crate::library::Library;
use crate::library::songs::SongRow;
use crate::queue::SongId;

/// A column to sort a Playlist's view by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SortColumn {
    Title,
    Artist,
    Album,
    Time,
    File,
}

/// A view-only sort. Songs with no value for the column go last; ties keep hand order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sort {
    pub column: SortColumn,
    #[serde(default)]
    pub descending: bool,
}

/// One entry of a Playlist as shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistEntry {
    /// Its place in the hand order (what removing and moving refer to).
    pub position: usize,
    /// Missing Songs keep their place; `song.status` says so.
    pub song: SongRow,
}

/// A Playlist as its page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistView {
    pub id: PlaylistId,
    pub name: String,
    pub kind: String,
    /// `user` or `imported:<rel_path>`.
    pub source: String,
    /// The folders it is in, outermost first.
    pub folders: Vec<(FolderId, String)>,
    /// A hand order saved by *Apply this order* can be restored.
    pub can_restore: bool,
    /// In hand order, or sorted by the view's sort.
    pub entries: Vec<PlaylistEntry>,
}

/// What to do when Songs being added are already in the Playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Duplicates {
    /// Add nothing and report them, so the user can be asked.
    Ask,
    AddAnyway,
    /// Add only the Songs not there yet.
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "outcome",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AddOutcome {
    Added {
        added: usize,
    },
    /// Nothing was added: these Songs are already in the Playlist ("Already in *name* ·
    /// Add anyway / Skip").
    AlreadyThere {
        songs: Vec<SongId>,
    },
}

/// A Playlist and its entries, in hand order or sorted by `sort` (the view only).
pub fn playlist(
    library: &Library,
    id: PlaylistId,
    sort: Option<Sort>,
) -> Result<PlaylistView, PlaylistError> {
    let conn = library.conn();
    let (name, kind, source, folder, previous) = conn
        .query_row(
            "SELECT name, kind, source, folder_id, previous_order FROM playlist WHERE id = ?1",
            [id.0.as_bytes()],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<Vec<u8>>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            },
        )
        .optional()?
        .ok_or(PlaylistError::NoPlaylist)?;
    let mut folders = Vec::new();
    let mut up = folder.map(uuid).transpose()?.map(FolderId);
    while let Some(f) = up {
        let name: String = conn.query_row(
            "SELECT name FROM playlist_folder WHERE id = ?1",
            [f.0.as_bytes()],
            |r| r.get(0),
        )?;
        folders.push((f, name));
        up = folder_parent(conn, f)?;
    }
    folders.reverse();
    let mut entries: Vec<PlaylistEntry> = rows(conn, id)?
        .into_iter()
        .enumerate()
        .map(|(position, song)| PlaylistEntry { position, song })
        .collect();
    if let Some(sort) = sort {
        sort_entries(&mut entries, sort);
    }
    Ok(PlaylistView {
        id,
        name,
        kind,
        source,
        folders,
        can_restore: !parse_order(previous.as_deref()).is_empty(),
        entries,
    })
}

/// A Playlist's Songs in hand order.
pub(super) fn rows(conn: &Connection, id: PlaylistId) -> rusqlite::Result<Vec<SongRow>> {
    let mut stmt = conn.prepare_cached(
        "SELECT s.id, s.rel_path, s.title, s.album, s.duration_ms, s.status, s.is_cloud_only,
                s.tags_state,
                (SELECT value FROM tag WHERE tag.song_id = s.id AND field = 'ARTIST'
                 ORDER BY ord LIMIT 1)
         FROM playlist_entry e JOIN song s ON s.id = e.song_id
         WHERE e.playlist_id = ?1 ORDER BY e.ord",
    )?;
    stmt.query_map([id.0.as_bytes()], |r| {
        Ok(SongRow {
            id: SongId(uuid(r.get(0)?)?),
            rel_path: r.get(1)?,
            title: r.get(2)?,
            album: r.get(3)?,
            duration_ms: r.get(4)?,
            status: r.get(5)?,
            cloud_only: r.get(6)?,
            tags_state: r.get(7)?,
            artist: r.get(8)?,
        })
    })?
    .collect()
}

fn file_name(rel_path: &str) -> &str {
    rel_path.rsplit('/').next().unwrap_or(rel_path)
}

/// The value a Song sorts by, or `None` (sorted last).
fn sort_key(song: &SongRow, column: SortColumn) -> Option<SortValue> {
    let text = |s: Option<&str>| {
        s.filter(|s| !s.trim().is_empty())
            .map(|s| SortValue::Text(fold(s)))
    };
    match column {
        SortColumn::Title => text(song.title.as_deref().or(Some(file_name(&song.rel_path)))),
        SortColumn::Artist => text(song.artist.as_deref()),
        SortColumn::Album => text(song.album.as_deref()),
        SortColumn::Time => song.duration_ms.map(SortValue::Number),
        SortColumn::File => Some(SortValue::Text(fold(&song.rel_path))),
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum SortValue {
    Number(i64),
    Text(String),
}

pub(super) fn sort_entries(entries: &mut [PlaylistEntry], sort: Sort) {
    let mut keyed: Vec<(Option<SortValue>, PlaylistEntry)> = entries
        .iter()
        .map(|e| (sort_key(&e.song, sort.column), e.clone()))
        .collect();
    keyed.sort_by(|(a, ea), (b, eb)| {
        let by_value = match (a, b) {
            (Some(a), Some(b)) if sort.descending => b.cmp(a),
            (Some(a), Some(b)) => a.cmp(b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        by_value.then(ea.position.cmp(&eb.position))
    });
    for (slot, (_, entry)) in entries.iter_mut().zip(keyed) {
        *slot = entry;
    }
}

/// A Playlist's Song ids in hand order.
fn song_ids(conn: &Connection, id: PlaylistId) -> rusqlite::Result<Vec<Uuid>> {
    let mut stmt = conn
        .prepare_cached("SELECT song_id FROM playlist_entry WHERE playlist_id = ?1 ORDER BY ord")?;
    stmt.query_map([id.0.as_bytes()], |r| uuid(r.get(0)?))?
        .collect()
}

/// Replaces a Playlist's entries with `songs`, in this order.
pub(super) fn write_entries(
    conn: &Connection,
    id: PlaylistId,
    songs: &[Uuid],
) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM playlist_entry WHERE playlist_id = ?1",
        [id.0.as_bytes()],
    )?;
    let mut insert = conn.prepare_cached(
        "INSERT INTO playlist_entry (playlist_id, ord, song_id) VALUES (?1, ?2, ?3)",
    )?;
    for (ord, song) in songs.iter().enumerate() {
        insert.execute(params![id.0.as_bytes(), ord as i64, song.as_bytes()])?;
    }
    Ok(())
}

/// `songs` without the ids that are no Song of this Library.
pub(super) fn existing_songs(conn: &Connection, songs: &[SongId]) -> rusqlite::Result<Vec<Uuid>> {
    let mut stmt = conn.prepare_cached("SELECT 1 FROM song WHERE id = ?1")?;
    let mut out = Vec::with_capacity(songs.len());
    for song in songs {
        if stmt.exists([song.0.as_bytes()])? {
            out.push(song.0);
        }
    }
    Ok(out)
}

/// Adds `songs` at the end of a Playlist. Duplicates are allowed, but with
/// [`Duplicates::Ask`] nothing is added if any of them is already there: the user is
/// asked first.
pub fn add_songs(
    library: &Library,
    id: PlaylistId,
    songs: &[SongId],
    duplicates: Duplicates,
) -> Result<AddOutcome, PlaylistError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    playlist_parent(&tx, id)?;
    let mut current = song_ids(&tx, id)?;
    let there: HashSet<Uuid> = current.iter().copied().collect();
    let mut new = existing_songs(&tx, songs)?;
    match duplicates {
        Duplicates::Ask => {
            let mut seen = HashSet::new();
            let already: Vec<SongId> = new
                .iter()
                .filter(|s| there.contains(s) && seen.insert(**s))
                .map(|s| SongId(*s))
                .collect();
            if !already.is_empty() {
                return Ok(AddOutcome::AlreadyThere { songs: already });
            }
        }
        Duplicates::AddAnyway => {}
        Duplicates::Skip => {
            let mut seen = there;
            new.retain(|s| seen.insert(*s));
        }
    }
    let added = new.len();
    current.extend(new);
    write_entries(&tx, id, &current)?;
    tx.commit()?;
    Ok(AddOutcome::Added { added })
}

/// Removes the entries at `positions` (hand order). Positions past the end are ignored.
pub fn remove_entries(
    library: &Library,
    id: PlaylistId,
    positions: &[usize],
) -> Result<(), PlaylistError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    playlist_parent(&tx, id)?;
    let remove: HashSet<usize> = positions.iter().copied().collect();
    let kept: Vec<Uuid> = song_ids(&tx, id)?
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !remove.contains(i))
        .map(|(_, s)| s)
        .collect();
    write_entries(&tx, id, &kept)?;
    tx.commit()?;
    Ok(())
}

/// Moves the entries at `positions` (keeping their order among themselves) to just
/// before the entry now at position `before`; `before` at or past the end moves them to
/// the end. Dragging in a Playlist's hand order.
pub fn move_entries(
    library: &Library,
    id: PlaylistId,
    positions: &[usize],
    before: usize,
) -> Result<(), PlaylistError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    playlist_parent(&tx, id)?;
    let mut songs = song_ids(&tx, id)?;
    move_positions(&mut songs, positions, before);
    write_entries(&tx, id, &songs)?;
    tx.commit()?;
    Ok(())
}

pub(super) fn move_positions<T>(list: &mut Vec<T>, positions: &[usize], before: usize) {
    let moving: HashSet<usize> = positions
        .iter()
        .copied()
        .filter(|&p| p < list.len())
        .collect();
    if moving.is_empty() {
        return;
    }
    let insert_at = (0..before.min(list.len()))
        .filter(|i| !moving.contains(i))
        .count();
    let mut moved = Vec::with_capacity(moving.len());
    let mut rest = Vec::with_capacity(list.len());
    for (i, item) in list.drain(..).enumerate() {
        if moving.contains(&i) {
            moved.push(item);
        } else {
            rest.push(item);
        }
    }
    let tail = rest.split_off(insert_at);
    rest.extend(moved);
    rest.extend(tail);
    *list = rest;
}

/// *Apply this order*: makes the view's sort the Playlist's hand order, first saving the
/// current hand order as `previous_order` (replacing any older one).
pub fn apply_order(library: &Library, id: PlaylistId, sort: Sort) -> Result<(), PlaylistError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    playlist_parent(&tx, id)?;
    let current = song_ids(&tx, id)?;
    let mut entries: Vec<PlaylistEntry> = rows(&tx, id)?
        .into_iter()
        .enumerate()
        .map(|(position, song)| PlaylistEntry { position, song })
        .collect();
    sort_entries(&mut entries, sort);
    let sorted: Vec<Uuid> = entries.iter().map(|e| e.song.id.0).collect();
    tx.execute(
        "UPDATE playlist SET previous_order = ?2 WHERE id = ?1",
        params![id.0.as_bytes(), format_order(&current)],
    )?;
    write_entries(&tx, id, &sorted)?;
    tx.commit()?;
    Ok(())
}

/// *Restore previous order*: brings back the hand order saved by *Apply this order*.
/// Songs added since are appended at the end (in their current order); Songs removed
/// since stay removed. The saved order is used up. Nothing happens if there is none.
pub fn restore_order(library: &Library, id: PlaylistId) -> Result<(), PlaylistError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    let previous: Option<String> = tx
        .query_row(
            "SELECT previous_order FROM playlist WHERE id = ?1",
            [id.0.as_bytes()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(PlaylistError::NoPlaylist)?;
    let previous = parse_order(previous.as_deref());
    if previous.is_empty() {
        return Ok(());
    }
    let current = song_ids(&tx, id)?;
    write_entries(&tx, id, &restored(&previous, &current))?;
    tx.execute(
        "UPDATE playlist SET previous_order = NULL WHERE id = ?1",
        [id.0.as_bytes()],
    )?;
    tx.commit()?;
    Ok(())
}

/// The saved order applied to the current entries: each saved Song still there takes
/// its saved place (as many times as it is still there), then the rest follow.
pub(super) fn restored(previous: &[Uuid], current: &[Uuid]) -> Vec<Uuid> {
    let mut left: HashMap<Uuid, usize> = HashMap::new();
    for s in current {
        *left.entry(*s).or_default() += 1;
    }
    let mut out = Vec::with_capacity(current.len());
    for s in previous {
        if let Some(n) = left.get_mut(s).filter(|n| **n > 0) {
            *n -= 1;
            out.push(*s);
        }
    }
    // What is left over was added since: it goes at the end, in its current order,
    // taking its latest occurrences.
    let mut extra = Vec::new();
    for s in current.iter().rev() {
        if let Some(n) = left.get_mut(s).filter(|n| **n > 0) {
            *n -= 1;
            extra.push(*s);
        }
    }
    extra.reverse();
    out.extend(extra);
    out
}

/// `previous_order` as stored: a JSON array of Song ids (32 hex digits each).
fn format_order(songs: &[Uuid]) -> String {
    let ids: Vec<String> = songs.iter().map(|s| s.simple().to_string()).collect();
    serde_json::to_string(&ids).expect("a list of strings serializes")
}

fn parse_order(stored: Option<&str>) -> Vec<Uuid> {
    let Some(stored) = stored else {
        return Vec::new();
    };
    match serde_json::from_str::<Vec<String>>(stored) {
        Ok(ids) => ids.iter().filter_map(|s| Uuid::parse_str(s).ok()).collect(),
        Err(e) => {
            log::warn!("ignoring an unreadable previous_order: {e}");
            Vec::new()
        }
    }
}
