//! Version links (#129; GLOSSARY.md: Version; docs/spec/library-database.md,
//! `version_link`): a Song marked as another version (remix, edit, extended mix, live,
//! acoustic, instrumental…) of another Song's Recording, **without merging the two
//! Recordings**. Plays, Swap in and Recording grouping never look at version links.
//!
//! **Stored:** `version_link` holds one decision per pair of Songs, `link` or `unlink`,
//! the smaller Song id first, like `recording_link`. Recording ids are derived, so
//! decisions name Songs and are read through the Songs' current Recordings: a link
//! between any Song of one Recording and any Song of another links the two Recordings.
//! Only [`link`], [`unlink`] and [`undo`] change it; reading Tags never does. A Song's
//! decisions follow it through Relink and Swap in ([`move_links`]) and go when it is
//! removed.
//!
//! **Versions of a Song** ([`other_versions`]): the Recordings reachable from its
//! Recording through links, both ways and transitively, so versions linked to the same
//! original are listed on each other's pages; then every Song of those Recordings.
//!
//! **Suggestions** ([`suggestions`]): a Song whose Title ends with a version label
//! ("(Extended Mix)", "- Skrillex Remix", "(Live)"…) and a Song whose Title is that
//! Title without its labels, sharing at least one folded Artist and in different
//! Recordings. The Title keys are `recordings::title::version_keys`, so the remaster
//! rule of #82 applies first. Never offered: pairs whose Recordings are already linked
//! (directly or through others) or that an `unlink` keeps apart.
//!
//! **Decisions** return a [`VersionUndo`] (the rows they replaced); [`undo`] puts those
//! back. Linking removes the unlinks between the two Recordings, unlinking removes the
//! links between them: the latest decision wins.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::app_data::now_ms;
use crate::fold::fold;
use crate::library::{Library, LibraryError};
use crate::now_playing::{AlbumRef, song_album};
use crate::queue::SongId;
use crate::recordings::title::{version_keys, version_label};

#[derive(Debug, thiserror::Error)]
pub enum VersionError {
    #[error("a Song can't be a version of itself")]
    SameSong,
    #[error("those Songs are copies of the same Recording, not versions of each other")]
    SameRecording,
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
pub enum VersionKind {
    /// One is a version of the other's Recording.
    Link,
    /// Not versions of each other: rejected in the Crate, or unlinked on a Song page.
    Unlink,
}

impl VersionKind {
    /// As stored in `version_link.kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            VersionKind::Link => "link",
            VersionKind::Unlink => "unlink",
        }
    }

    fn parse(s: &str) -> Self {
        if s == "link" {
            VersionKind::Link
        } else {
            VersionKind::Unlink
        }
    }
}

/// A `version_link` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredVersionDecision {
    pub song: SongId,
    pub other: SongId,
    pub kind: VersionKind,
    pub decided_at: i64,
}

/// What a [`link`] or [`unlink`] replaced, for [`undo`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionUndo {
    /// The pair decided about.
    pub song: SongId,
    pub other: SongId,
    /// The rows the decision removed: the pair's earlier one, and the opposite
    /// decisions between the two Recordings.
    pub removed: Vec<StoredVersionDecision>,
}

/// A suggested version link: a Housekeeping Crate item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionSuggestion {
    /// The Song whose Title has a version label.
    pub version: SongId,
    /// The Song whose Title is that Title without it.
    pub original: SongId,
    /// The version's label, as its Title spells it.
    pub label: String,
}

/// Another version of a Song: a Song of a Recording linked to its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OtherVersion {
    pub song: SongId,
    /// Its version label ("Extended Mix"), or `None` when its Title has none.
    pub label: Option<String>,
    /// The Album it is on, or `None`.
    pub album: Option<AlbumRef>,
    /// Whether a link joins its Recording to the Song's directly (so the Song page can
    /// unlink it), rather than through another version.
    pub linked: bool,
}

// ---------------------------------------------------------------------------------------
// Queries

/// The decision stored for two Songs, if any.
pub fn decision(
    library: &Library,
    song: SongId,
    other: SongId,
) -> Result<Option<VersionKind>, LibraryError> {
    let kind: Option<String> = library
        .conn()
        .query_row(
            "SELECT kind FROM version_link
             WHERE (song_id = ?1 AND other_song_id = ?2) OR (song_id = ?2 AND other_song_id = ?1)",
            params![song.0.as_bytes(), other.0.as_bytes()],
            |r| r.get(0),
        )
        .optional()?;
    Ok(kind.as_deref().map(VersionKind::parse))
}

/// The other versions of `song`: every Song of the Recordings linked to its Recording,
/// directly or through other versions, by Title then path.
pub fn other_versions(library: &Library, song: SongId) -> Result<Vec<OtherVersion>, LibraryError> {
    let conn = library.conn();
    let own: Option<i64> = conn
        .query_row(
            "SELECT recording_id FROM song WHERE id = ?1",
            [song.0.as_bytes()],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let Some(own) = own else {
        return Ok(Vec::new());
    };
    let mut linked = conn.prepare_cached(
        "SELECT o.recording_id FROM song s
         JOIN version_link l ON l.song_id = s.id JOIN song o ON o.id = l.other_song_id
         WHERE s.recording_id = ?1 AND l.kind = 'link' AND o.recording_id IS NOT NULL
         UNION
         SELECT o.recording_id FROM song s
         JOIN version_link l ON l.other_song_id = s.id JOIN song o ON o.id = l.song_id
         WHERE s.recording_id = ?1 AND l.kind = 'link' AND o.recording_id IS NOT NULL",
    )?;
    let mut seen: HashSet<i64> = HashSet::from([own]);
    let mut direct: HashSet<i64> = HashSet::new();
    let mut family: Vec<i64> = Vec::new();
    let mut pending = vec![own];
    while let Some(recording) = pending.pop() {
        for other in linked.query_map([recording], |r| r.get::<_, i64>(0))? {
            let other = other?;
            if recording == own && other != own {
                direct.insert(other);
            }
            if seen.insert(other) {
                family.push(other);
                pending.push(other);
            }
        }
    }

    let mut songs = conn.prepare_cached(
        "SELECT id, coalesce(title, rel_path), rel_path FROM song WHERE recording_id = ?1",
    )?;
    let mut found: Vec<(String, String, OtherVersion)> = Vec::new();
    for recording in family {
        let rows = songs.query_map([recording], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (id, title, rel_path) = row?;
            let Ok(id) = Uuid::from_slice(&id) else {
                continue;
            };
            let id = SongId(id);
            found.push((
                fold(&title),
                rel_path,
                OtherVersion {
                    song: id,
                    label: version_label(&title),
                    album: song_album(conn, id)?,
                    linked: direct.contains(&recording),
                },
            ));
        }
    }
    found.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    Ok(found.into_iter().map(|(_, _, v)| v).collect())
}

/// Version-link suggestions for the Housekeeping Crate, computed on demand: one per
/// pair of Recordings, ordered by the original's Title, then the version's.
pub fn suggestions(library: &Library) -> Result<Vec<VersionSuggestion>, LibraryError> {
    Ok(suggestions_in(library.conn())?)
}

/// A Song as suggestions see it.
struct Candidate {
    id: Vec<u8>,
    recording: i64,
    title: String,
    key: String,
    base: String,
}

fn suggestions_in(conn: &Connection) -> rusqlite::Result<Vec<VersionSuggestion>> {
    // Each Song's folded Artists.
    let mut artists: HashMap<Vec<u8>, Vec<String>> = HashMap::new();
    {
        let mut stmt =
            conn.prepare("SELECT song_id, value_key FROM song_facet WHERE facet = 'artist'")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            artists.entry(r.get(0)?).or_default().push(r.get(1)?);
        }
    }

    // Songs with a version label, and the others indexed by Title key and Artist.
    let mut songs: Vec<Candidate> = Vec::new();
    let mut versions: Vec<usize> = Vec::new();
    let mut originals: HashMap<String, HashMap<String, Vec<usize>>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT id, title, recording_id FROM song
             WHERE title IS NOT NULL AND recording_id IS NOT NULL",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let id: Vec<u8> = r.get(0)?;
            let Some(song_artists) = artists.get(&id) else {
                continue;
            };
            let title: String = r.get(1)?;
            let (key, base) = version_keys(&title);
            if base.is_empty() {
                continue;
            }
            let at = songs.len();
            if key == base {
                let by_artist = originals.entry(key.clone()).or_default();
                for artist in song_artists {
                    by_artist.entry(artist.clone()).or_default().push(at);
                }
            } else {
                versions.push(at);
            }
            songs.push(Candidate {
                id,
                recording: r.get(2)?,
                title,
                key,
                base,
            });
        }
    }
    if versions.is_empty() {
        return Ok(Vec::new());
    }

    // Recordings already linked (directly or through others), and pairs kept apart.
    let mut families = Families::default();
    let mut apart: HashSet<(i64, i64)> = HashSet::new();
    {
        let mut stmt = conn.prepare(
            "SELECT a.recording_id, b.recording_id, l.kind = 'link' FROM version_link l
             JOIN song a ON a.id = l.song_id
             JOIN song b ON b.id = l.other_song_id
             WHERE a.recording_id IS NOT NULL AND b.recording_id IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, bool>(2)?,
            ))
        })?;
        for row in rows {
            let (a, b, is_link) = row?;
            if is_link {
                families.join(a, b);
            } else {
                apart.insert((a.min(b), a.max(b)));
            }
        }
    }

    // One pair of Songs per pair of Recordings: the smallest ids.
    let mut pairs: HashMap<(i64, i64), (usize, usize)> = HashMap::new();
    for &v in &versions {
        let version = &songs[v];
        let Some(by_artist) = originals.get(&version.base) else {
            continue;
        };
        for artist in &artists[&version.id] {
            for &o in by_artist.get(artist).into_iter().flatten() {
                let original = &songs[o];
                let (a, b) = (version.recording, original.recording);
                let pair = (a.min(b), a.max(b));
                if a == b || apart.contains(&pair) || families.same(a, b) {
                    continue;
                }
                pairs
                    .entry(pair)
                    .and_modify(|best| {
                        let (bv, bo) = *best;
                        if (&version.id, &original.id) < (&songs[bv].id, &songs[bo].id) {
                            *best = (v, o);
                        }
                    })
                    .or_insert((v, o));
            }
        }
    }

    // By the original's Title, then the version's.
    let mut ordered: Vec<(usize, usize)> = pairs.into_values().collect();
    ordered.sort_by(|&(v1, o1), &(v2, o2)| {
        let key = |v: usize, o: usize| (&songs[o].key, &songs[v].key, &songs[v].id, &songs[o].id);
        key(v1, o1).cmp(&key(v2, o2))
    });
    let mut out = Vec::with_capacity(ordered.len());
    for (v, o) in ordered {
        let (version, original) = (&songs[v], &songs[o]);
        let (Ok(vid), Ok(oid)) = (
            Uuid::from_slice(&version.id),
            Uuid::from_slice(&original.id),
        ) else {
            continue;
        };
        out.push(VersionSuggestion {
            version: SongId(vid),
            original: SongId(oid),
            label: version_label(&version.title).unwrap_or_default(),
        });
    }
    Ok(out)
}

/// Recordings joined by version links (union-find over Recording ids).
#[derive(Default)]
struct Families(HashMap<i64, i64>);

impl Families {
    fn root(&mut self, mut x: i64) -> i64 {
        while let Some(&p) = self.0.get(&x) {
            if p == x {
                break;
            }
            let grand = self.0.get(&p).copied().unwrap_or(p);
            self.0.insert(x, grand);
            x = p;
        }
        x
    }

    fn join(&mut self, a: i64, b: i64) {
        let (ra, rb) = (self.root(a), self.root(b));
        if ra != rb {
            self.0.insert(ra.max(rb), ra.min(rb));
        }
    }

    fn same(&mut self, a: i64, b: i64) -> bool {
        self.root(a) == self.root(b)
    }
}

// ---------------------------------------------------------------------------------------
// Decisions

/// Marks two Songs as versions of each other's Recording. Unlinks between their two
/// Recordings are removed: the latest decision wins. Refused for two copies of one
/// Recording. Returns what it replaced, for [`undo`].
pub fn link(library: &Library, song: SongId, other: SongId) -> Result<VersionUndo, VersionError> {
    decide(library, song, other, VersionKind::Link)
}

/// Marks two Songs as not versions of each other (**Reject link** in the Crate,
/// **Unlink** on a Song page): links between their two Recordings are removed, and the
/// pair isn't suggested again. Returns what it replaced, for [`undo`].
pub fn unlink(library: &Library, song: SongId, other: SongId) -> Result<VersionUndo, VersionError> {
    decide(library, song, other, VersionKind::Unlink)
}

/// Undoes a [`link`] or [`unlink`]: the pair's decision is removed and the rows it
/// replaced come back with their original times. Rows naming a Song no longer in the
/// Library are skipped.
pub fn undo(library: &Library, undo: &VersionUndo) -> Result<(), VersionError> {
    library.require_read_write()?;
    if undo.song == undo.other {
        return Err(VersionError::SameSong);
    }
    let tx = library.conn().unchecked_transaction()?;
    let (a, b) = ordered(undo.song, undo.other);
    tx.execute(
        "DELETE FROM version_link
         WHERE (song_id = ?1 AND other_song_id = ?2) OR (song_id = ?2 AND other_song_id = ?1)",
        params![a, b],
    )?;
    for d in &undo.removed {
        if d.song == d.other {
            continue;
        }
        let (x, y) = ordered(d.song, d.other);
        tx.execute(
            "INSERT OR REPLACE INTO version_link (song_id, other_song_id, kind, decided_at)
             SELECT ?1, ?2, ?3, ?4
             WHERE EXISTS (SELECT 1 FROM song WHERE id = ?1)
               AND EXISTS (SELECT 1 FROM song WHERE id = ?2)",
            params![x, y, d.kind.as_str(), d.decided_at],
        )?;
    }
    tx.commit()?;
    Ok(())
}

fn decide(
    library: &Library,
    song: SongId,
    other: SongId,
    kind: VersionKind,
) -> Result<VersionUndo, VersionError> {
    library.require_read_write()?;
    if song == other {
        return Err(VersionError::SameSong);
    }
    let tx = library.conn().unchecked_transaction()?;
    let mut recordings = Vec::new();
    for id in [song, other] {
        let recording: Option<Option<i64>> = tx
            .query_row(
                "SELECT recording_id FROM song WHERE id = ?1",
                [id.0.as_bytes()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(recording) = recording else {
            return Err(VersionError::UnknownSong(id.0));
        };
        recordings.push(recording);
    }
    if kind == VersionKind::Link && recordings[0].is_some() && recordings[0] == recordings[1] {
        return Err(VersionError::SameRecording);
    }
    let (a, b) = ordered(song, other);
    let pair = "(song_id = ?1 AND other_song_id = ?2) OR (song_id = ?2 AND other_song_id = ?1)";
    let mut removed = stored_where(&tx, "", pair, &a, &b)?;
    tx.execute(
        &format!("DELETE FROM version_link WHERE {pair}"),
        params![a, b],
    )?;
    // The opposite decisions between the two Recordings.
    let between = "WITH ra(id) AS (SELECT ?1 UNION SELECT id FROM song
                         WHERE recording_id = (SELECT recording_id FROM song WHERE id = ?1)),
              rb(id) AS (SELECT ?2 UNION SELECT id FROM song
                         WHERE recording_id = (SELECT recording_id FROM song WHERE id = ?2))";
    let opposite = format!(
        "kind = '{}'
           AND ((song_id IN (SELECT id FROM ra) AND other_song_id IN (SELECT id FROM rb))
             OR (song_id IN (SELECT id FROM rb) AND other_song_id IN (SELECT id FROM ra)))",
        match kind {
            VersionKind::Link => VersionKind::Unlink,
            VersionKind::Unlink => VersionKind::Link,
        }
        .as_str()
    );
    removed.extend(stored_where(&tx, between, &opposite, &a, &b)?);
    tx.execute(
        &format!("{between} DELETE FROM version_link WHERE {opposite}"),
        params![a, b],
    )?;
    tx.execute(
        "INSERT INTO version_link (song_id, other_song_id, kind, decided_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![a, b, kind.as_str(), now_ms()],
    )?;
    tx.commit()?;
    Ok(VersionUndo {
        song,
        other,
        removed,
    })
}

/// Two Songs' ids as stored: the smaller first.
fn ordered(song: SongId, other: SongId) -> (Vec<u8>, Vec<u8>) {
    let (x, y) = (song.0.as_bytes().to_vec(), other.0.as_bytes().to_vec());
    if x < y { (x, y) } else { (y, x) }
}

/// `version_link` rows matching `condition`, after an optional `WITH` clause (`?1` and
/// `?2` are the pair).
fn stored_where(
    conn: &Connection,
    with: &str,
    condition: &str,
    a: &[u8],
    b: &[u8],
) -> rusqlite::Result<Vec<StoredVersionDecision>> {
    let mut stmt = conn.prepare(&format!(
        "{with} SELECT song_id, other_song_id, kind, decided_at FROM version_link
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
            out.push(StoredVersionDecision {
                song: SongId(x),
                other: SongId(y),
                kind: VersionKind::parse(&kind),
                decided_at,
            });
        }
    }
    Ok(out)
}

/// Moves Song `from`'s decisions to Song `into` (Relink and Swap in), inside the
/// caller's transaction. A decision `into` already has about the same Song wins; one
/// about `into` itself is dropped.
pub(crate) fn move_links(conn: &Connection, from: &[u8], into: &[u8]) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO version_link (song_id, other_song_id, kind, decided_at)
         SELECT min(?2, o), max(?2, o), kind, decided_at FROM (
             SELECT other_song_id AS o, kind, decided_at FROM version_link WHERE song_id = ?1
             UNION ALL
             SELECT song_id, kind, decided_at FROM version_link WHERE other_song_id = ?1)
         WHERE o <> ?2",
        [from, into],
    )?;
    conn.execute(
        "DELETE FROM version_link WHERE song_id = ?1 OR other_song_id = ?1",
        [from],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
