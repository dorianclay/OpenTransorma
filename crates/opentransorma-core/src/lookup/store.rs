//! Lookup's side of the Library Database: which Songs to look up next, storing what was
//! found, and the suggestions the Housekeeping Crate shows, accepts and dismisses.
//!
//! A Song is looked up again when its file changed since (its size or modified time,
//! as the scan and the tag editor record them): its Tags may have. Until then its
//! suggestions are hidden.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use uuid::Uuid;

use super::{Field, Group, GroupSong, SongOutcome, Source, now_ms};
use crate::housekeeping::title_is_only_the_file_name;
use crate::library::songs::{self, SongRow, absolute_path};
use crate::library::{Library, LibraryError};
use crate::queue::SongId;
use crate::tag_editor::FieldChange;

/// The Songs that can be looked up: present, with Tags read.
const LOOKABLE: &str = "s.status = 'present' AND s.tags_state = 'read'";

/// The next group whose lookup is due: one with a Song never looked up, or whose file
/// changed since. `None` when every Song is up to date, or the Library is open read-only
/// (what is found couldn't be stored).
pub fn next_group(library: &Library) -> Result<Option<Group>, LibraryError> {
    if library.is_read_only() {
        return Ok(None);
    }
    let conn = library.conn();
    let next: Option<Vec<u8>> = conn
        .query_row(
            &format!(
                "SELECT s.id FROM song s LEFT JOIN lookup_song l ON l.song_id = s.id
                 WHERE {LOOKABLE}
                   AND (l.song_id IS NULL OR l.size IS NOT s.size OR l.mtime IS NOT s.mtime)
                 LIMIT 1"
            ),
            [],
            |r| r.get(0),
        )
        .optional()?;
    match next.and_then(|id| Uuid::from_slice(&id).ok()) {
        Some(id) => group_for(library, SongId(id)),
        None => Ok(None),
    }
}

/// The group `song` is looked up in: its Album's Songs, or just itself when it is on no
/// Album. `None` for a Song that can't be looked up (not present, Tags not read) or a
/// read-only Library.
pub fn group_for(library: &Library, song: SongId) -> Result<Option<Group>, LibraryError> {
    if library.is_read_only() {
        return Ok(None);
    }
    let conn = library.conn();
    let album_key: Option<Option<String>> = conn
        .query_row(
            &format!("SELECT s.album_key FROM song s WHERE s.id = ?1 AND {LOOKABLE}"),
            [song.0.as_bytes()],
            |r| r.get(0),
        )
        .optional()?;
    let Some(album_key) = album_key else {
        return Ok(None);
    };
    let ids: Vec<Vec<u8>> = match &album_key {
        Some(key) => conn
            .prepare(&format!(
                "SELECT s.id FROM song s WHERE s.album_key = ?1 AND {LOOKABLE}
                 ORDER BY s.disc_no, s.track_no, s.rel_path"
            ))?
            .query_map([key], |r| r.get(0))?
            .collect::<Result<_, _>>()?,
        None => vec![song.0.as_bytes().to_vec()],
    };
    let mut loaded = Vec::with_capacity(ids.len());
    for id in ids {
        loaded.extend(load_song(library, conn, &id)?);
    }
    Ok(group_of(loaded, album_key.is_some()))
}

/// The group made of these Songs: one Album's when `on_album`, else a loose track's.
/// `None` when there are none.
pub(crate) fn group_of(loaded: Vec<Loaded>, on_album: bool) -> Option<Group> {
    let mut songs = Vec::with_capacity(loaded.len());
    let mut album = None;
    let mut album_artist = None;
    let mut first_artist = None;
    let mut compilation = false;
    for loaded in loaded {
        album = album.or(loaded.album);
        album_artist = album_artist.or(loaded.album_artist);
        first_artist = first_artist.or(loaded.artist);
        compilation |= loaded.compilation;
        songs.push(loaded.song);
    }
    if songs.is_empty() {
        return None;
    }
    let artist = match (album_artist, compilation) {
        (Some(a), _) => Some(a),
        (None, true) if album.is_some() => Some("Various Artists".to_owned()),
        (None, _) => first_artist,
    };
    Some(Group {
        album: if on_album { album } else { None },
        artist,
        songs,
    })
}

/// One Song (or a file staged for Import) as lookup sees it, with what its group needs.
pub(crate) struct Loaded {
    pub(crate) song: GroupSong,
    album: Option<String>,
    album_artist: Option<String>,
    artist: Option<String>,
    compilation: bool,
}

/// What [`loaded`] needs about one file.
pub(crate) struct Seen {
    pub(crate) id: SongId,
    pub(crate) path: PathBuf,
    pub(crate) cloud_only: bool,
    pub(crate) size: Option<i64>,
    pub(crate) mtime: Option<i64>,
    /// Its root-relative path (or file name), to tell a Title that is only the file name.
    pub(crate) rel_path: String,
    pub(crate) fields: crate::tags::SongFields,
    pub(crate) duration_ms: Option<i64>,
    /// Its Tags, by field.
    pub(crate) tags: BTreeMap<String, Vec<String>>,
}

/// The fields `seen` leaves empty, and its current values, as lookup weighs them.
pub(crate) fn loaded(seen: Seen) -> Loaded {
    let Seen {
        id,
        path,
        cloud_only,
        size,
        mtime,
        rel_path,
        fields,
        duration_ms,
        tags,
    } = seen;
    let crate::tags::SongFields {
        title,
        album,
        album_artist,
        year,
        track_no,
        disc_no,
        is_compilation: compilation,
        ..
    } = fields;
    let has = |field: &str| {
        tags.get(field)
            .is_some_and(|v| v.iter().any(|v| !v.trim().is_empty()))
    };
    let album = non_empty(album);
    let on_album = album.is_some();
    let mut missing = BTreeSet::new();
    let real_title = !title_is_only_the_file_name(title.as_deref(), &rel_path);
    let checks = [
        (Field::Title, !real_title),
        (Field::Artist, !has("ARTIST")),
        (Field::Album, !on_album),
        (
            Field::AlbumArtist,
            !has("ALBUMARTIST") && on_album && !compilation,
        ),
        (Field::Date, year.is_none()),
        (Field::TrackNumber, track_no.is_none() && on_album),
        (Field::DiscNumber, disc_no.is_none() && on_album),
        (Field::Genre, !has("GENRE")),
        (Field::Style, !has("STYLE")),
    ];
    for (field, gap) in checks {
        if gap {
            missing.insert(field);
        }
    }
    let mut current = BTreeMap::new();
    for field in Field::ALL {
        let values = match field {
            Field::Cover => continue,
            Field::Date => tags
                .get("DATE")
                .or_else(|| tags.get("YEAR"))
                .cloned()
                .unwrap_or_default(),
            f => tags.get(f.as_str()).cloned().unwrap_or_default(),
        };
        current.insert(field, values);
    }
    let first = |field: &str| {
        tags.get(field)
            .and_then(|v| v.iter().find(|v| !v.trim().is_empty()))
            .map(|v| v.trim().to_owned())
    };
    Loaded {
        album_artist: first("ALBUMARTIST").or(non_empty(album_artist)),
        artist: first("ARTIST"),
        album,
        compilation,
        song: GroupSong {
            id,
            path,
            cloud_only,
            size,
            mtime,
            title: real_title.then(|| non_empty(title)).flatten(),
            length_ms: duration_ms.and_then(|d| u64::try_from(d).ok()),
            track_no: track_no.and_then(|n| u32::try_from(n).ok()),
            disc_no: disc_no.and_then(|n| u32::try_from(n).ok()),
            missing,
            current,
        },
    }
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

fn load_song(
    library: &Library,
    conn: &Connection,
    id: &[u8],
) -> Result<Option<Loaded>, LibraryError> {
    let row = conn
        .query_row(
            "SELECT rel_path, is_cloud_only, size, mtime, title, album, album_artist, year,
                    duration_ms, track_no, disc_no, is_compilation
             FROM song WHERE id = ?1",
            [id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, bool>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<i64>>(7)?,
                    r.get::<_, Option<i64>>(8)?,
                    r.get::<_, Option<i64>>(9)?,
                    r.get::<_, Option<i64>>(10)?,
                    r.get::<_, bool>(11)?,
                ))
            },
        )
        .optional()?;
    let Some((
        rel_path,
        cloud_only,
        size,
        mtime,
        title,
        album,
        album_artist,
        year,
        duration_ms,
        track_no,
        disc_no,
        compilation,
    )) = row
    else {
        return Ok(None);
    };
    let Ok(uuid) = Uuid::from_slice(id) else {
        return Ok(None);
    };
    let mut tags: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut stmt = conn.prepare_cached(
        "SELECT field, value FROM tag WHERE song_id = ?1
           AND field IN ('TITLE', 'ARTIST', 'ALBUM', 'ALBUMARTIST', 'DATE', 'YEAR',
                         'TRACKNUMBER', 'DISCNUMBER', 'GENRE', 'STYLE')
         ORDER BY field, ord",
    )?;
    let mut rows = stmt.query([id])?;
    while let Some(r) = rows.next()? {
        tags.entry(r.get(0)?).or_default().push(r.get(1)?);
    }
    Ok(Some(loaded(Seen {
        id: SongId(uuid),
        path: absolute_path(library.root_folder(), &rel_path),
        cloud_only,
        size,
        mtime,
        rel_path,
        fields: crate::tags::SongFields {
            title,
            album,
            album_artist,
            year,
            track_no,
            disc_no,
            is_compilation: compilation,
            isrc: None,
        },
        duration_ms,
        tags,
    })))
}

/// Stores what lookup found for `group`: each Song's outcome (so it isn't looked up
/// again until its file changes) and its suggestions, replacing earlier ones. A value
/// the user dismissed for a field isn't stored again. Returns whether the suggestions
/// changed.
pub fn record(
    library: &Library,
    group: &Group,
    found: &[SongOutcome],
) -> Result<bool, LibraryError> {
    library.require_read_write()?;
    let conn = library.conn();
    let tx = conn.unchecked_transaction()?;
    let now = now_ms();
    let mut changed = false;
    for outcome in found {
        let Some(song) = group.songs.iter().find(|s| s.id == outcome.song) else {
            continue;
        };
        let id = song.id.0.as_bytes();
        let exists: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM song WHERE id = ?1)",
            [id],
            |r| r.get(0),
        )?;
        if !exists {
            continue;
        }
        tx.execute(
            "INSERT OR REPLACE INTO lookup_song (song_id, size, mtime, checked_at, outcome, needs_discogs)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, song.size, song.mtime, now, outcome.outcome.as_str(), outcome.needs_discogs],
        )?;
        let before: HashSet<(String, String)> = tx
            .prepare("SELECT field, suggested FROM lookup_suggestion WHERE song_id = ?1")?
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        tx.execute("DELETE FROM lookup_suggestion WHERE song_id = ?1", [id])?;
        let mut after = HashSet::new();
        for s in &outcome.suggestions {
            let suggested = serde_json::to_string(&s.values).unwrap_or_default();
            let dismissed: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM lookup_dismissal
                                WHERE song_id = ?1 AND field = ?2 AND suggested = ?3)",
                params![id, s.field.as_str(), suggested],
                |r| r.get(0),
            )?;
            if dismissed {
                continue;
            }
            let current = song.current.get(&s.field).cloned().unwrap_or_default();
            let ord = Field::ALL.iter().position(|f| *f == s.field).unwrap_or(0);
            tx.execute(
                "INSERT INTO lookup_suggestion (song_id, field, ord, current, suggested, source,
                     release_id, release_title, confidence, media_type, found_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    id,
                    s.field.as_str(),
                    ord as i64,
                    serde_json::to_string(&current).unwrap_or_default(),
                    suggested,
                    s.source.as_str(),
                    s.release_id,
                    s.release_title,
                    s.confidence,
                    s.media_type,
                    now
                ],
            )?;
            after.insert((s.field.as_str().to_owned(), suggested));
        }
        changed |= before != after;
    }
    tx.commit()?;
    Ok(changed)
}

/// One suggested value, as the Housekeeping Crate shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub id: i64,
    pub song: SongId,
    pub field: Field,
    /// What the Song holds now.
    pub current: Vec<String>,
    /// The values suggested; for `COVER`, the image's SHA-256 (fetch the image with
    /// [`suggestion_cover`]).
    pub suggested: Vec<String>,
    pub source: Source,
    /// The release (MusicBrainz id, or Discogs number) it came from, and its title.
    pub release_id: String,
    pub release_title: String,
    /// 0 to 1.
    pub confidence: f64,
    pub media_type: Option<String>,
    pub found_at: i64,
}

/// A page of suggestions, by Song path then field.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionPage {
    pub total: usize,
    pub offset: usize,
    pub items: Vec<Suggestion>,
    /// Every Song the page names.
    pub songs: Vec<SongRow>,
}

/// The suggestions on offer: not dismissed, for Songs whose file hasn't changed since
/// they were found.
const LIVE: &str = "FROM lookup_suggestion g
     JOIN lookup_song l ON l.song_id = g.song_id
     JOIN song s ON s.id = g.song_id
     WHERE s.status = 'present' AND l.size IS s.size AND l.mtime IS s.mtime";

fn suggestion(r: &rusqlite::Row<'_>) -> rusqlite::Result<Option<Suggestion>> {
    let song: Vec<u8> = r.get(1)?;
    let field: String = r.get(2)?;
    let source: String = r.get(5)?;
    let (Ok(song), Some(field), Some(source)) = (
        Uuid::from_slice(&song),
        Field::parse(&field),
        Source::parse(&source),
    ) else {
        return Ok(None);
    };
    let list = |json: String| serde_json::from_str::<Vec<String>>(&json).unwrap_or_default();
    Ok(Some(Suggestion {
        id: r.get(0)?,
        song: SongId(song),
        field,
        current: list(r.get(3)?),
        suggested: list(r.get(4)?),
        source,
        release_id: r.get(6)?,
        release_title: r.get(7)?,
        confidence: r.get(8)?,
        media_type: r.get(9)?,
        found_at: r.get(10)?,
    }))
}

const COLUMNS: &str = "g.id, g.song_id, g.field, g.current, g.suggested, g.source, g.release_id,
     g.release_title, g.confidence, g.media_type, g.found_at";

/// `limit` suggestions from `offset`, ordered by Song path, then field.
pub fn suggestions(
    library: &Library,
    offset: usize,
    limit: usize,
) -> Result<SuggestionPage, LibraryError> {
    let conn = library.conn();
    let total: i64 = conn.query_row(&format!("SELECT count(*) {LIVE}"), [], |r| r.get(0))?;
    let items: Vec<Suggestion> = conn
        .prepare(&format!(
            "SELECT {COLUMNS} {LIVE} ORDER BY s.rel_path, s.id, g.ord LIMIT ?1 OFFSET ?2"
        ))?
        .query_map(params![limit as i64, offset as i64], suggestion)?
        .filter_map(Result::transpose)
        .collect::<Result<_, _>>()?;
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for item in &items {
        if seen.insert(item.song)
            && let Some(row) = songs::song(library, item.song)?
        {
            rows.push(row);
        }
    }
    Ok(SuggestionPage {
        total: usize::try_from(total).unwrap_or(0),
        offset,
        items,
        songs: rows,
    })
}

fn live(conn: &Connection, ids: &[i64]) -> Result<Vec<Suggestion>, LibraryError> {
    let mut stmt = conn.prepare(&format!("SELECT {COLUMNS} {LIVE} AND g.id = ?1"))?;
    let mut out = Vec::new();
    for id in ids {
        if let Some(s) = stmt.query_row([id], suggestion).optional()?.flatten() {
            out.push(s);
        }
    }
    Ok(out)
}

/// Accepting suggestions for one Song: what the tag editor's save takes (nothing is
/// written here).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Accepted {
    pub song: SongId,
    /// `Set` changes, each expecting the value the suggestion was found against, so a
    /// field changed on disk since is a conflict, not overwritten.
    pub changes: Vec<FieldChange>,
    /// The new front cover's SHA-256, in this device's lookup cache.
    pub cover: Option<String>,
}

/// What accepting the suggestions `ids` would save, per Song, for the tag editor's
/// save (its write guard and Undo). Suggestions no longer on offer are left out.
pub fn accept(library: &Library, ids: &[i64]) -> Result<Vec<Accepted>, LibraryError> {
    let mut out: Vec<Accepted> = Vec::new();
    for s in live(library.conn(), ids)? {
        let index = match out.iter().position(|a| a.song == s.song) {
            Some(i) => i,
            None => {
                out.push(Accepted {
                    song: s.song,
                    changes: Vec::new(),
                    cover: None,
                });
                out.len() - 1
            }
        };
        let entry = &mut out[index];
        match s.field {
            Field::Cover => entry.cover = s.suggested.into_iter().next(),
            field => entry.changes.push(FieldChange::Set {
                field: field.as_str().to_owned(),
                values: s.suggested,
                shown: Some(s.current),
            }),
        }
    }
    Ok(out)
}

/// Dismisses suggestions: that value is never offered again for that Song and field.
/// Returns how many were dismissed.
pub fn dismiss(library: &Library, ids: &[i64]) -> Result<usize, LibraryError> {
    library.require_read_write()?;
    let conn = library.conn();
    let tx = conn.unchecked_transaction()?;
    let now = now_ms();
    let mut n = 0;
    for id in ids {
        tx.execute(
            "INSERT OR IGNORE INTO lookup_dismissal (song_id, field, suggested, dismissed_at)
             SELECT song_id, field, suggested, ?2 FROM lookup_suggestion WHERE id = ?1",
            params![id, now],
        )?;
        n += tx.execute("DELETE FROM lookup_suggestion WHERE id = ?1", [id])?;
    }
    tx.commit()?;
    Ok(n)
}

/// The cover a suggestion offers: its SHA-256 in this device's lookup cache.
pub fn suggestion_cover(library: &Library, id: i64) -> Result<Option<String>, LibraryError> {
    Ok(live(library.conn(), &[id])?
        .into_iter()
        .find(|s| s.field == Field::Cover)
        .and_then(|s| s.suggested.into_iter().next()))
}

/// Forgets the lookups that left Genre, Style or a cover missing for want of a Discogs
/// token, so they are looked up again (a token was just set). Returns how many.
pub fn forget_checked_without_discogs(library: &Library) -> Result<usize, LibraryError> {
    library.require_read_write()?;
    Ok(library
        .conn()
        .execute("DELETE FROM lookup_song WHERE needs_discogs = 1", [])?)
}

/// How many Songs have been looked up, and are still due.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub checked: usize,
    pub due: usize,
}

/// Lookup's progress through the Library.
pub fn progress(library: &Library) -> Result<Progress, LibraryError> {
    let (checked, due): (i64, i64) = library.conn().query_row(
        &format!(
            "SELECT count(*) FILTER (WHERE l.size IS s.size AND l.mtime IS s.mtime),
                    count(*) FILTER (WHERE l.song_id IS NULL OR l.size IS NOT s.size
                                     OR l.mtime IS NOT s.mtime)
             FROM song s LEFT JOIN lookup_song l ON l.song_id = s.id WHERE {LOOKABLE}"
        ),
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(Progress {
        checked: usize::try_from(checked).unwrap_or(0),
        due: usize::try_from(due).unwrap_or(0),
    })
}
