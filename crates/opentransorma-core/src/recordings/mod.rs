//! Recordings: which Songs are copies of the same music (GLOSSARY.md: Recording;
//! docs/spec/library-database.md, `recording` and `recording_link`).
//!
//! **Derived:** every Song has a `recording_id`. Songs are grouped by ISRC
//! (`song.isrc_key`, the ISRC normalised by [`normalize_isrc`]) and by the user's links,
//! and kept apart by the user's unlinks:
//!
//! 1. Links are applied first, oldest decision first.
//! 2. Then Songs sharing an ISRC are joined, in Song id order.
//! 3. A join that would put two unlinked Songs in one Recording is refused, so an unlink
//!    always wins over ISRCs and links.
//!
//! Recording ids are kept where they can be: a regrouped Recording keeps the smallest id
//! its Songs had that no other Recording has kept, so Songs whose grouping didn't change
//! keep their `recording_id`.
//!
//! **Stored:** `recording_link` holds one decision per pair of Songs, `link` or `unlink`,
//! stored with the smaller Song id first. It is never touched by reading Tags, so it
//! survives rescans; only [`link`], [`unlink`], [`forget`] and [`undo`] change it.
//!
//! **Undo:** [`link`] and [`unlink`] return a [`LinkUndo`], the decisions they replaced
//! (the pair's own, and for a link the unlinks it removed). [`undo`] removes the pair's
//! decision and puts those back with their original times, then regroups, so the
//! grouping is what it was. For a Housekeeping Crate suggestion nothing was replaced, so
//! undoing it is [`forget`] for that pair and the suggestion comes back.
//!
//! **Suggestions:** Songs in different Recordings whose folded Title and set of folded
//! Artists are the same, and whose durations are within [`DURATION_TOLERANCE_MS`], are
//! offered in the Housekeeping Crate ([`suggestions`]). Trailing remaster, "Original Mix" and
//! "Album Version" labels don't count when comparing Titles (see `title.rs` for the
//! rule), so "Song (Remastered 2011)" is offered with "Song". Accepting one is [`link`];
//! rejecting it is [`unlink`], which also stops it being offered again. A remix or an
//! edit is a different Recording: its Title differs ("(Extended Mix)", "(Radio Edit)"),
//! or, if it was tagged with the same Title, its duration does.
//!
//! Grouping runs for each batch of Songs whose Tags were just read ([`regroup_songs`],
//! called by the tag readers), after each decision, and for the whole Library on
//! [`regroup_all`].

mod group;
pub(crate) mod title;

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::app_data::now_ms;
use crate::library::{Library, LibraryError};
use crate::queue::SongId;
use group::Groups;
use title::suggestion_title_key;

/// How far apart two Songs' durations may be for them to be suggested as one Recording.
/// Remasters and compilation copies differ by a second or two; edits by much more.
pub const DURATION_TOLERANCE_MS: i64 = 5_000;

#[derive(Debug, thiserror::Error)]
pub enum RecordingError {
    #[error("a Song can't be linked to or unlinked from itself")]
    SameSong,
    #[error("Song {0} is not in this Library")]
    UnknownSong(Uuid),
    #[error(transparent)]
    Library(#[from] LibraryError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// A user decision about two Songs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// The same Recording.
    Link,
    /// Different Recordings, whatever their ISRCs say.
    Unlink,
}

impl LinkKind {
    /// As stored in `recording_link.kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            LinkKind::Link => "link",
            LinkKind::Unlink => "unlink",
        }
    }

    fn parse(s: &str) -> Self {
        if s == "link" {
            LinkKind::Link
        } else {
            LinkKind::Unlink
        }
    }
}

/// A `recording_link` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredDecision {
    pub song: SongId,
    pub other: SongId,
    pub kind: LinkKind,
    pub decided_at: i64,
}

/// What a [`link`] or [`unlink`] replaced, for [`undo`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkUndo {
    /// The pair decided about.
    pub song: SongId,
    pub other: SongId,
    /// The decisions the change removed: the pair's earlier one, and for a link the
    /// unlinks that kept the two Recordings apart.
    pub removed: Vec<StoredDecision>,
}

/// An Album another copy of a Song's Recording is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumRef {
    pub key: String,
    pub title: String,
    pub album_artist: String,
    pub is_compilation: bool,
}

/// Two Songs that look like the same Recording but aren't grouped as one: a
/// Housekeeping Crate item. Accept with [`link`], reject with [`unlink`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkSuggestion {
    pub song: SongId,
    pub other: SongId,
    /// `song`'s Title, as tagged.
    pub title: String,
    /// `song`'s Artists, joined with ", ".
    pub artist: String,
}

/// An ISRC's comparison key: upper case, without hyphens or spaces. `None` unless it is
/// well-formed (ISO 3901: two letters, three letters or digits, seven digits), so
/// placeholders such as `0` or `000000000000` group nothing.
pub fn normalize_isrc(isrc: &str) -> Option<String> {
    let key: String = isrc
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let b = key.as_bytes();
    let well_formed = b.len() == 12
        && b[..2].iter().all(u8::is_ascii_alphabetic)
        && b[2..5].iter().all(u8::is_ascii_alphanumeric)
        && b[5..].iter().all(u8::is_ascii_digit);
    well_formed.then_some(key)
}

// ---------------------------------------------------------------------------------------
// Queries

/// The other Songs of `song`'s Recording: present ones first, then by path.
pub fn recording_songs(library: &Library, song: SongId) -> Result<Vec<SongId>, LibraryError> {
    let mut stmt = library.conn().prepare(
        "SELECT o.id FROM song s
         JOIN song o ON o.recording_id = s.recording_id AND o.id <> s.id
         WHERE s.id = ?1
         ORDER BY o.status <> 'present', o.rel_path, o.id",
    )?;
    let rows = stmt.query_map([song.0.as_bytes()], |r| r.get::<_, Vec<u8>>(0))?;
    let mut songs = Vec::new();
    for id in rows {
        if let Ok(uuid) = Uuid::from_slice(&id?) {
            songs.push(SongId(uuid));
        }
    }
    Ok(songs)
}

/// The Albums `song`'s Recording is on besides `song`'s own, by title.
pub fn other_albums(library: &Library, song: SongId) -> Result<Vec<AlbumRef>, LibraryError> {
    let mut stmt = library.conn().prepare(
        "SELECT DISTINCT a.key, a.title, a.album_artist, a.is_compilation FROM song s
         JOIN song o ON o.recording_id = s.recording_id AND o.id <> s.id
         JOIN album a ON a.key = o.album_key
         WHERE s.id = ?1 AND a.key IS NOT s.album_key
         ORDER BY a.title COLLATE NOCASE, a.album_artist COLLATE NOCASE, a.key",
    )?;
    let albums = stmt
        .query_map([song.0.as_bytes()], |r| {
            Ok(AlbumRef {
                key: r.get(0)?,
                title: r.get(1)?,
                album_artist: r.get(2)?,
                is_compilation: r.get(3)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(albums)
}

/// The decision stored for two Songs, if any.
pub fn decision(
    library: &Library,
    song: SongId,
    other: SongId,
) -> Result<Option<LinkKind>, LibraryError> {
    let kind: Option<String> = library
        .conn()
        .query_row(
            "SELECT kind FROM recording_link
             WHERE (song_id = ?1 AND other_song_id = ?2) OR (song_id = ?2 AND other_song_id = ?1)",
            params![song.0.as_bytes(), other.0.as_bytes()],
            |r| r.get(0),
        )
        .optional()?;
    Ok(kind.as_deref().map(LinkKind::parse))
}

/// Recording-link suggestions for the Housekeeping Crate, computed on demand: one per
/// pair of Recordings with a Song of the same Title and Artists, unless an unlink keeps
/// those Recordings apart. Ordered by Title, then Artists.
pub fn suggestions(library: &Library) -> Result<Vec<LinkSuggestion>, LibraryError> {
    Ok(suggestions_in(library.conn())?)
}

fn suggestions_in(conn: &Connection) -> rusqlite::Result<Vec<LinkSuggestion>> {
    // Each Song's Artists, in order.
    let mut artists: HashMap<Vec<u8>, Vec<(String, String)>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT song_id, value_key, value FROM song_facet WHERE facet = 'artist'
             ORDER BY song_id, ord",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            artists
                .entry(r.get(0)?)
                .or_default()
                .push((r.get(1)?, r.get(2)?));
        }
    }

    // Songs by Title key (folded, without remaster labels) and folded Artists.
    struct Candidate {
        id: Vec<u8>,
        recording: i64,
        duration_ms: Option<i64>,
        title: String,
        artist: String,
    }
    let mut groups: BTreeMap<(String, String), Vec<Candidate>> = BTreeMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id, title, recording_id, duration_ms FROM song
             WHERE title IS NOT NULL AND recording_id IS NOT NULL",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let id: Vec<u8> = r.get(0)?;
            let Some(song_artists) = artists.get(&id) else {
                continue;
            };
            let title: String = r.get(1)?;
            let title_key = suggestion_title_key(&title);
            if title_key.is_empty() {
                continue;
            }
            let mut keys: Vec<&str> = song_artists.iter().map(|(k, _)| k.as_str()).collect();
            keys.sort_unstable();
            keys.dedup();
            let artist = song_artists
                .iter()
                .map(|(_, v)| v.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            groups
                .entry((title_key, keys.join("\u{1f}")))
                .or_default()
                .push(Candidate {
                    id,
                    recording: r.get(2)?,
                    duration_ms: r.get(3)?,
                    title,
                    artist,
                });
        }
    }

    // Pairs of Recordings an unlink keeps apart.
    let mut apart: HashSet<(i64, i64)> = HashSet::new();
    {
        let mut stmt = conn.prepare(
            "SELECT a.recording_id, b.recording_id FROM recording_link l
             JOIN song a ON a.id = l.song_id
             JOIN song b ON b.id = l.other_song_id
             WHERE l.kind = 'unlink'
               AND a.recording_id IS NOT NULL AND b.recording_id IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            let (a, b) = row?;
            apart.insert((a.min(b), a.max(b)));
        }
    }

    let mut out = Vec::new();
    for candidates in groups.into_values() {
        // One Song per Recording: the one with the smallest id.
        let mut by_recording: BTreeMap<i64, &Candidate> = BTreeMap::new();
        for c in &candidates {
            by_recording
                .entry(c.recording)
                .and_modify(|best| {
                    if c.id < best.id {
                        *best = c;
                    }
                })
                .or_insert(c);
        }
        if by_recording.len() < 2 {
            continue;
        }
        let mut reps: Vec<&Candidate> = by_recording.into_values().collect();
        reps.sort_by(|a, b| a.id.cmp(&b.id));
        for (i, a) in reps.iter().enumerate() {
            for b in &reps[i + 1..] {
                let pair = (a.recording.min(b.recording), a.recording.max(b.recording));
                if apart.contains(&pair) {
                    continue;
                }
                if let (Some(x), Some(y)) = (a.duration_ms, b.duration_ms)
                    && (x - y).abs() > DURATION_TOLERANCE_MS
                {
                    continue;
                }
                let (Ok(song), Ok(other)) = (Uuid::from_slice(&a.id), Uuid::from_slice(&b.id))
                else {
                    continue;
                };
                out.push(LinkSuggestion {
                    song: SongId(song),
                    other: SongId(other),
                    title: a.title.clone(),
                    artist: a.artist.clone(),
                });
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------
// Decisions

/// Records that two Songs are the same Recording, and regroups them. Unlinks that kept
/// their two Recordings apart are removed: the latest decision wins. Returns what it
/// replaced, for [`undo`].
pub fn link(library: &Library, song: SongId, other: SongId) -> Result<LinkUndo, RecordingError> {
    decide(library, song, other, Some(LinkKind::Link))
}

/// Records that two Songs are different Recordings, and regroups them. Survives
/// rescans and Tag edits. Returns what it replaced, for [`undo`].
pub fn unlink(library: &Library, song: SongId, other: SongId) -> Result<LinkUndo, RecordingError> {
    decide(library, song, other, Some(LinkKind::Unlink))
}

/// Removes the decision about two Songs, if any, so their grouping is automatic again.
/// Returns whether there was one.
pub fn forget(library: &Library, song: SongId, other: SongId) -> Result<bool, RecordingError> {
    decide(library, song, other, None).map(|undo| !undo.removed.is_empty())
}

/// Undoes a [`link`] or [`unlink`]: the pair's decision is removed and the decisions it
/// replaced come back with their original times, then the Songs are regrouped. Rows
/// naming a Song no longer in the Library are skipped.
pub fn undo(library: &Library, undo: &LinkUndo) -> Result<(), RecordingError> {
    library.require_read_write()?;
    if undo.song == undo.other {
        return Err(RecordingError::SameSong);
    }
    let tx = library.conn().unchecked_transaction()?;
    let (a, b) = ordered(undo.song, undo.other);
    tx.execute(
        "DELETE FROM recording_link
         WHERE (song_id = ?1 AND other_song_id = ?2) OR (song_id = ?2 AND other_song_id = ?1)",
        params![a, b],
    )?;
    let mut touched = vec![a, b];
    for d in &undo.removed {
        if d.song == d.other {
            continue;
        }
        let (x, y) = ordered(d.song, d.other);
        tx.execute(
            "INSERT OR REPLACE INTO recording_link (song_id, other_song_id, kind, decided_at)
             SELECT ?1, ?2, ?3, ?4
             WHERE EXISTS (SELECT 1 FROM song WHERE id = ?1)
               AND EXISTS (SELECT 1 FROM song WHERE id = ?2)",
            params![x, y, d.kind.as_str(), d.decided_at],
        )?;
        touched.extend([x, y]);
    }
    regroup_songs(&tx, &touched)?;
    tx.commit()?;
    Ok(())
}

/// Two Songs' ids as stored: the smaller first.
fn ordered(song: SongId, other: SongId) -> (Vec<u8>, Vec<u8>) {
    let (x, y) = (song.0.as_bytes().to_vec(), other.0.as_bytes().to_vec());
    if x < y { (x, y) } else { (y, x) }
}

/// `recording_link` rows matching `condition`, after an optional `WITH` clause (`?1`
/// and `?2` are the pair).
fn stored_where(
    conn: &Connection,
    with: &str,
    condition: &str,
    a: &[u8],
    b: &[u8],
) -> rusqlite::Result<Vec<StoredDecision>> {
    let mut stmt = conn.prepare(&format!(
        "{with} SELECT song_id, other_song_id, kind, decided_at FROM recording_link
         WHERE {condition}"
    ))?;
    let rows = stmt.query_map(params![a, b], |r| {
        Ok((
            r.get::<_, Vec<u8>>(0)?,
            r.get::<_, Vec<u8>>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (x, y, kind, decided_at) = row?;
        if let (Ok(x), Ok(y)) = (Uuid::from_slice(&x), Uuid::from_slice(&y)) {
            out.push(StoredDecision {
                song: SongId(x),
                other: SongId(y),
                kind: LinkKind::parse(&kind),
                decided_at,
            });
        }
    }
    Ok(out)
}

fn decide(
    library: &Library,
    song: SongId,
    other: SongId,
    kind: Option<LinkKind>,
) -> Result<LinkUndo, RecordingError> {
    library.require_read_write()?;
    if song == other {
        return Err(RecordingError::SameSong);
    }
    let tx = library.conn().unchecked_transaction()?;
    for id in [song, other] {
        let exists = tx
            .query_row(
                "SELECT 1 FROM song WHERE id = ?1",
                [id.0.as_bytes()],
                |_| Ok(()),
            )
            .optional()?;
        if exists.is_none() {
            return Err(RecordingError::UnknownSong(id.0));
        }
    }
    let (a, b) = ordered(song, other);
    let pair = "(song_id = ?1 AND other_song_id = ?2) OR (song_id = ?2 AND other_song_id = ?1)";
    let mut removed = stored_where(&tx, "", pair, &a, &b)?;
    tx.execute(
        &format!("DELETE FROM recording_link WHERE {pair}"),
        params![a, b],
    )?;
    if kind == Some(LinkKind::Link) {
        // The unlinks that kept the two Recordings apart.
        let recordings = "WITH ra(id) AS (SELECT ?1 UNION SELECT id FROM song
                             WHERE recording_id = (SELECT recording_id FROM song WHERE id = ?1)),
                  rb(id) AS (SELECT ?2 UNION SELECT id FROM song
                             WHERE recording_id = (SELECT recording_id FROM song WHERE id = ?2))";
        let apart = "kind = 'unlink'
               AND ((song_id IN (SELECT id FROM ra) AND other_song_id IN (SELECT id FROM rb))
                 OR (song_id IN (SELECT id FROM rb) AND other_song_id IN (SELECT id FROM ra)))";
        removed.extend(stored_where(&tx, recordings, apart, &a, &b)?);
        tx.execute(
            &format!("{recordings} DELETE FROM recording_link WHERE {apart}"),
            params![a, b],
        )?;
    }
    if let Some(kind) = kind {
        tx.execute(
            "INSERT INTO recording_link (song_id, other_song_id, kind, decided_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![a, b, kind.as_str(), now_ms()],
        )?;
    }
    regroup_songs(&tx, &[a, b])?;
    tx.commit()?;
    Ok(LinkUndo {
        song,
        other,
        removed,
    })
}

// ---------------------------------------------------------------------------------------
// Grouping

/// Regroups every Song of the Library into Recordings.
pub fn regroup_all(library: &Library) -> Result<(), LibraryError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    regroup_all_in(&tx)?;
    tx.commit()?;
    Ok(())
}

/// A Song as grouping sees it.
struct Node {
    id: Vec<u8>,
    /// Its `recording_id` before regrouping.
    old: Option<i64>,
    isrc_key: Option<String>,
}

/// `(song_id, other_song_id, is_link, decided_at)` from `recording_link`.
type Decision = (Vec<u8>, Vec<u8>, bool, i64);

/// Regroups the Songs whose ISRC (or decisions) just changed, and every Song grouped
/// with them before or after: the Songs reachable from them through shared Recordings,
/// ISRCs and links. Runs inside the caller's transaction.
pub(crate) fn regroup_songs(conn: &Connection, song_ids: &[Vec<u8>]) -> rusqlite::Result<()> {
    if song_ids.is_empty() {
        return Ok(());
    }
    refresh_isrc_keys(conn, song_ids)?;

    let mut song = conn.prepare_cached("SELECT recording_id, isrc_key FROM song WHERE id = ?1")?;
    let mut same_recording = conn.prepare_cached("SELECT id FROM song WHERE recording_id = ?1")?;
    let mut same_isrc = conn.prepare_cached("SELECT id FROM song WHERE isrc_key = ?1")?;
    let mut decided = conn.prepare_cached(
        "SELECT song_id, other_song_id, kind = 'link', decided_at FROM recording_link
         WHERE song_id = ?1
         UNION ALL
         SELECT song_id, other_song_id, kind = 'link', decided_at FROM recording_link
         WHERE other_song_id = ?1",
    )?;

    let mut seen: HashSet<Vec<u8>> = HashSet::new();
    let mut pending: Vec<Vec<u8>> = song_ids.to_vec();
    let mut nodes = Vec::new();
    let mut decisions: BTreeMap<(Vec<u8>, Vec<u8>), (bool, i64)> = BTreeMap::new();
    while let Some(id) = pending.pop() {
        if seen.contains(&id) {
            continue;
        }
        seen.insert(id.clone());
        let Some((old, isrc_key)) = song
            .query_row([&id], |r| {
                Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .optional()?
        else {
            continue;
        };
        if let Some(recording) = old {
            for other in same_recording.query_map([recording], |r| r.get::<_, Vec<u8>>(0))? {
                pending.push(other?);
            }
        }
        if let Some(key) = &isrc_key {
            for other in same_isrc.query_map([key], |r| r.get::<_, Vec<u8>>(0))? {
                pending.push(other?);
            }
        }
        let rows = decided.query_map([&id], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, bool>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;
        for row in rows {
            let (a, b, is_link, at) = row?;
            if is_link {
                pending.push(if a == id { b.clone() } else { a.clone() });
            }
            decisions.insert((a, b), (is_link, at));
        }
        nodes.push(Node { id, old, isrc_key });
    }
    nodes.sort_by(|a, b| a.id.cmp(&b.id));
    let mut decisions: Vec<Decision> = decisions
        .into_iter()
        .map(|((a, b), (is_link, at))| (a, b, is_link, at))
        .collect();
    decisions.sort_by(|x, y| (x.3, &x.0, &x.1).cmp(&(y.3, &y.0, &y.1)));
    assign(conn, &nodes, &decisions)
}

/// Regroups every Song, inside the caller's transaction.
pub(crate) fn regroup_all_in(conn: &Connection) -> rusqlite::Result<()> {
    {
        let mut stmt = conn.prepare("SELECT id, isrc, isrc_key FROM song")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })?;
        let mut set = conn.prepare_cached("UPDATE song SET isrc_key = ?2 WHERE id = ?1")?;
        for row in rows {
            let (id, isrc, old) = row?;
            let key = isrc.as_deref().and_then(normalize_isrc);
            if key != old {
                set.execute(params![id, key])?;
            }
        }
    }
    let nodes: Vec<Node> = conn
        .prepare("SELECT id, recording_id, isrc_key FROM song ORDER BY id")?
        .query_map([], |r| {
            Ok(Node {
                id: r.get(0)?,
                old: r.get(1)?,
                isrc_key: r.get(2)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let decisions: Vec<Decision> = conn
        .prepare(
            "SELECT song_id, other_song_id, kind = 'link', decided_at FROM recording_link
             ORDER BY decided_at, song_id, other_song_id",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<Result<_, _>>()?;
    assign(conn, &nodes, &decisions)?;
    conn.execute(
        "DELETE FROM recording WHERE id NOT IN
             (SELECT recording_id FROM song WHERE recording_id IS NOT NULL)",
        [],
    )?;
    Ok(())
}

/// Brings `song.isrc_key` up to date with `song.isrc` for these Songs.
fn refresh_isrc_keys(conn: &Connection, song_ids: &[Vec<u8>]) -> rusqlite::Result<()> {
    let mut get = conn.prepare_cached("SELECT isrc, isrc_key FROM song WHERE id = ?1")?;
    let mut set = conn.prepare_cached("UPDATE song SET isrc_key = ?2 WHERE id = ?1")?;
    for id in song_ids {
        let Some((isrc, old)) = get
            .query_row([id], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                ))
            })
            .optional()?
        else {
            continue;
        };
        let key = isrc.as_deref().and_then(normalize_isrc);
        if key != old {
            set.execute(params![id, key])?;
        }
    }
    Ok(())
}

/// Groups `nodes` (sorted by id; together they hold every Song of their old
/// Recordings) and writes their `recording_id`s. `decisions` are in the order they were
/// made; those naming a Song outside `nodes` are ignored.
fn assign(conn: &Connection, nodes: &[Node], decisions: &[Decision]) -> rusqlite::Result<()> {
    let index: HashMap<&[u8], usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_slice(), i))
        .collect();
    let pair = |d: &Decision| Some((*index.get(d.0.as_slice())?, *index.get(d.1.as_slice())?));
    let unlinks: Vec<(usize, usize)> = decisions.iter().filter(|d| !d.2).filter_map(pair).collect();
    let mut groups = Groups::new(nodes.len(), &unlinks);
    for (a, b) in decisions.iter().filter(|d| d.2).filter_map(pair) {
        groups.join(a, b);
    }
    let mut by_isrc: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, n) in nodes.iter().enumerate() {
        if let Some(key) = &n.isrc_key {
            by_isrc.entry(key).or_default().push(i);
        }
    }
    for members in by_isrc.values() {
        for (k, &m) in members.iter().enumerate().skip(1) {
            for &p in &members[..k] {
                groups.join(p, m);
            }
        }
    }

    // Recordings in the order of their smallest Song id.
    let mut slot: HashMap<usize, usize> = HashMap::new();
    let mut recordings: Vec<Vec<usize>> = Vec::new();
    for i in 0..nodes.len() {
        let root = groups.root(i);
        let s = *slot.entry(root).or_insert_with(|| {
            recordings.push(Vec::new());
            recordings.len() - 1
        });
        recordings[s].push(i);
    }

    let mut next: i64 =
        conn.query_row("SELECT coalesce(max(id), 0) + 1 FROM recording", [], |r| {
            r.get(0)
        })?;
    let mut insert = conn.prepare_cached("INSERT INTO recording (id) VALUES (?1)")?;
    let mut set = conn.prepare_cached("UPDATE song SET recording_id = ?2 WHERE id = ?1")?;
    let mut kept: HashSet<i64> = HashSet::new();
    for members in &recordings {
        let reuse = members
            .iter()
            .filter_map(|&i| nodes[i].old)
            .filter(|id| !kept.contains(id))
            .min();
        let id = match reuse {
            Some(id) => id,
            None => {
                let id = next;
                next += 1;
                insert.execute([id])?;
                id
            }
        };
        kept.insert(id);
        for &i in members {
            if nodes[i].old != Some(id) {
                set.execute(params![nodes[i].id, id])?;
            }
        }
    }

    // Recordings these Songs left behind.
    let mut drop = conn.prepare_cached(
        "DELETE FROM recording WHERE id = ?1
           AND NOT EXISTS (SELECT 1 FROM song WHERE recording_id = ?1)",
    )?;
    let left: HashSet<i64> = nodes
        .iter()
        .filter_map(|n| n.old)
        .filter(|id| !kept.contains(id))
        .collect();
    for id in left {
        drop.execute([id])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
