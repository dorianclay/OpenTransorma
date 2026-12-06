//! Computing each kind of item from the Library Database, in the order the Crate lists
//! them, with what each item's dismissal fingerprint is based on.

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{Connection, params_from_iter};
use xxhash_rust::xxh3::Xxh3;

use super::{
    CrateError, Detail, Item, ItemKind, JOINERS, Spelling, VariantField, first_scan_at, song_id,
};
use crate::facets::{Facet, facet_field};
use crate::fold::fold;
use crate::library::Library;
use crate::now_playing::song_album;
use crate::playlists::PlaylistId;
use crate::queue::SongId;
use crate::tags::UnimportableCause;

/// An item, and the data its fingerprint is computed from.
pub(super) struct Found {
    pub item: Item,
    pub basis: Basis,
}

/// What an item is based on: some values, plus the Tags of some Songs (so a dismissed
/// Song item comes back when the Song's Tags change). Hashed only when a dismissal
/// needs comparing.
#[derive(Default)]
pub(super) struct Basis {
    bytes: Vec<u8>,
    songs: Vec<Vec<u8>>,
}

impl Basis {
    fn new() -> Self {
        Self::default()
    }

    fn text(mut self, value: &str) -> Self {
        self.bytes
            .extend_from_slice(&(value.len() as u64).to_le_bytes());
        self.bytes.extend_from_slice(value.as_bytes());
        self
    }

    fn int(mut self, value: Option<i64>) -> Self {
        match value {
            Some(v) => {
                self.bytes.push(1);
                self.bytes.extend_from_slice(&v.to_le_bytes());
            }
            None => self.bytes.push(0),
        }
        self
    }

    fn song_tags(mut self, song: &[u8]) -> Self {
        self.songs.push(song.to_vec());
        self
    }

    /// XXH3-128 of the values and the Songs' Tags and tag-derived columns.
    pub(super) fn fingerprint(&self, conn: &Connection) -> rusqlite::Result<Vec<u8>> {
        let mut hasher = Xxh3::new();
        hasher.update(&self.bytes);
        let mut columns = conn.prepare_cached(
            "SELECT tags_state, title, album, album_artist, year, duration_ms, is_compilation,
                    isrc
             FROM song WHERE id = ?1",
        )?;
        let mut tags = conn.prepare_cached(
            "SELECT field, value, native_multi FROM tag WHERE song_id = ?1 ORDER BY field, ord",
        )?;
        for song in &self.songs {
            let mut basis = Basis::new().text("song");
            let mut rows = columns.query([song])?;
            if let Some(r) = rows.next()? {
                basis = basis
                    .text(&r.get::<_, String>(0)?)
                    .text(&r.get::<_, Option<String>>(1)?.unwrap_or_default())
                    .text(&r.get::<_, Option<String>>(2)?.unwrap_or_default())
                    .text(&r.get::<_, Option<String>>(3)?.unwrap_or_default())
                    .int(r.get(4)?)
                    .int(r.get(5)?)
                    .int(r.get(6)?)
                    .text(&r.get::<_, Option<String>>(7)?.unwrap_or_default());
            }
            let mut rows = tags.query([song])?;
            while let Some(r) = rows.next()? {
                basis = basis
                    .text(&r.get::<_, String>(0)?)
                    .text(&r.get::<_, String>(1)?)
                    .int(Some(r.get(2)?));
            }
            hasher.update(&basis.bytes);
        }
        Ok(hasher.digest128().to_le_bytes().to_vec())
    }
}

/// Every item of `kind`, dismissed or not, in list order.
pub(super) fn collect(library: &Library, kind: ItemKind) -> Result<Vec<Found>, CrateError> {
    let conn = library.conn();
    Ok(match kind {
        ItemKind::WriteFailure => write_failures(conn)?,
        ItemKind::Unimportable => unimportable(conn)?,
        ItemKind::Missing => missing(conn)?,
        ItemKind::UnresolvedMatch => unresolved_matches(conn)?,
        ItemKind::RecordingSuggestion => recording_suggestions(library)?,
        ItemKind::VersionSuggestion => version_suggestions(library)?,
        ItemKind::PlaylistChanged => changed_playlists(conn)?,
        ItemKind::UnmatchedEntry => unmatched_entries(conn)?,
        ItemKind::ByHand => by_hand(conn)?,
        ItemKind::New => new_songs(conn)?,
        ItemKind::TagGap => tag_gaps(conn, &super::actions::checklist_in(conn)?)?,
        ItemKind::LooseTrack => loose_tracks(conn)?,
        ItemKind::SpellingVariant => spelling_variants(conn)?,
        ItemKind::SuspiciousSeparator => suspicious_separators(library)?,
        ItemKind::NotReadYet => not_read_yet(conn)?,
    })
}

fn found(kind: ItemKind, subject: String, detail: Detail, basis: Basis) -> Found {
    Found {
        item: Item {
            kind,
            subject,
            dismissed: false,
            detail,
        },
        basis,
    }
}

fn write_failures(conn: &Connection) -> rusqlite::Result<Vec<Found>> {
    let mut stmt = conn.prepare(
        "SELECT id, song_id, attempted_at, fields, reason FROM write_failure
         ORDER BY attempted_at DESC, id DESC",
    )?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let Some(song) = song_id(&r.get::<_, Vec<u8>>(1)?) else {
            continue;
        };
        let attempted_at: i64 = r.get(2)?;
        let fields_json: String = r.get(3)?;
        let reason: String = r.get(4)?;
        let fields: Vec<String> = serde_json::from_str(&fields_json).unwrap_or_default();
        let basis = Basis::new()
            .int(Some(attempted_at))
            .text(&fields_json)
            .text(&reason);
        out.push(found(
            ItemKind::WriteFailure,
            id.to_string(),
            Detail::WriteFailure {
                id,
                song,
                attempted_at,
                fields,
                reason,
            },
            basis,
        ));
    }
    Ok(out)
}

/// Unimportable Songs, by path, with why. Based on the file's size and modified time:
/// a file that changed comes back.
fn unimportable(conn: &Connection) -> rusqlite::Result<Vec<Found>> {
    let mut stmt = conn.prepare(
        "SELECT id, size, mtime, unimportable_cause, unimportable_detail FROM song
         WHERE status = 'unimportable' ORDER BY rel_path, id",
    )?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let Some(song) = song_id(&r.get::<_, Vec<u8>>(0)?) else {
            continue;
        };
        let basis = Basis::new().int(r.get(1)?).int(r.get(2)?);
        let cause: Option<String> = r.get(3)?;
        out.push(found(
            ItemKind::Unimportable,
            song.0.to_string(),
            Detail::Unimportable {
                song,
                cause: cause.as_deref().and_then(UnimportableCause::parse),
                detail: r.get(4)?,
            },
            basis,
        ));
    }
    Ok(out)
}

fn missing(conn: &Connection) -> rusqlite::Result<Vec<Found>> {
    let mut stmt = conn.prepare(
        "SELECT id, last_seen_at,
                (SELECT count(DISTINCT playlist_id) FROM playlist_entry WHERE song_id = s.id)
         FROM song s WHERE status = 'missing' ORDER BY rel_path, id",
    )?;
    let mut copies = conn.prepare_cached(
        "SELECT o.id FROM song s
         JOIN song o ON o.recording_id = s.recording_id AND o.id <> s.id
         WHERE s.id = ?1 AND o.status <> 'missing'
         ORDER BY o.status <> 'present', o.rel_path, o.id",
    )?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let id: Vec<u8> = r.get(0)?;
        let Some(song) = song_id(&id) else {
            continue;
        };
        let last_seen_at: i64 = r.get(1)?;
        let playlists: i64 = r.get(2)?;
        let copies: Vec<SongId> = copies
            .query_map([&id], |r| r.get::<_, Vec<u8>>(0))?
            .filter_map(|id| id.ok().and_then(|id| song_id(&id)))
            .collect();
        out.push(found(
            ItemKind::Missing,
            song.0.to_string(),
            Detail::Missing {
                song,
                last_seen_at,
                playlists: usize::try_from(playlists).unwrap_or(0),
                copies,
            },
            Basis::new().int(Some(last_seen_at)),
        ));
    }
    Ok(out)
}

/// Unresolved matches by path. Their rows are written afresh by every scan, so the
/// subject is the file's path.
fn unresolved_matches(conn: &Connection) -> rusqlite::Result<Vec<Found>> {
    let mut stmt = conn.prepare(
        "SELECT rel_path, size, mtime, candidate_song_ids FROM unresolved_match
         ORDER BY rel_path, id",
    )?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let rel_path: String = r.get(0)?;
        let size: i64 = r.get(1)?;
        let mtime: i64 = r.get(2)?;
        let ids: String = r.get(3)?;
        let candidates = parse_candidates(&ids);
        let basis = Basis::new().int(Some(size)).int(Some(mtime)).text(&ids);
        out.push(found(
            ItemKind::UnresolvedMatch,
            rel_path.clone(),
            Detail::UnresolvedMatch {
                rel_path,
                size,
                mtime,
                candidates,
            },
            basis,
        ));
    }
    Ok(out)
}

/// `unresolved_match.candidate_song_ids`: a JSON array of hex Song ids.
pub(super) fn parse_candidates(json: &str) -> Vec<SongId> {
    let hex: Vec<String> = serde_json::from_str(json).unwrap_or_default();
    hex.iter()
        .filter_map(|h| uuid::Uuid::try_parse(h).ok().map(SongId))
        .collect()
}

fn recording_suggestions(library: &Library) -> Result<Vec<Found>, CrateError> {
    let conn = library.conn();
    crate::recordings::suggestions(library)?
        .into_iter()
        .map(|s| {
            let basis = Basis::new()
                .song_tags(s.song.0.as_bytes())
                .song_tags(s.other.0.as_bytes());
            Ok(found(
                ItemKind::RecordingSuggestion,
                suggestion_subject(s.song, s.other),
                Detail::RecordingSuggestion {
                    song: s.song,
                    other: s.other,
                    song_album: song_album(conn, s.song)?,
                    other_album: song_album(conn, s.other)?,
                },
                basis,
            ))
        })
        .collect()
}

fn version_suggestions(library: &Library) -> Result<Vec<Found>, CrateError> {
    let conn = library.conn();
    crate::versions::suggestions(library)?
        .into_iter()
        .map(|s| {
            let basis = Basis::new()
                .song_tags(s.version.0.as_bytes())
                .song_tags(s.original.0.as_bytes());
            Ok(found(
                ItemKind::VersionSuggestion,
                suggestion_subject(s.version, s.original),
                Detail::VersionSuggestion {
                    version: s.version,
                    original: s.original,
                    label: s.label,
                    version_album: song_album(conn, s.version)?,
                    original_album: song_album(conn, s.original)?,
                },
                basis,
            ))
        })
        .collect()
}

/// A suggestion's subject: both Song ids, the smaller first.
pub(super) fn suggestion_subject(a: SongId, b: SongId) -> String {
    let (a, b) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    format!("{}+{}", a.0, b.0)
}

/// Imported playlist files changed on disk whose Playlist still exists. (A file whose
/// Playlist the user deleted isn't offered for re-import.)
fn changed_playlists(conn: &Connection) -> rusqlite::Result<Vec<Found>> {
    let mut stmt = conn.prepare(
        "SELECT i.rel_path, i.playlist_id, p.name, i.changed_at FROM playlist_import i
         JOIN playlist p ON p.id = i.playlist_id
         WHERE i.changed_at IS NOT NULL
         ORDER BY i.rel_path",
    )?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let rel_path: String = r.get(0)?;
        let Ok(playlist) = uuid::Uuid::from_slice(&r.get::<_, Vec<u8>>(1)?) else {
            continue;
        };
        let changed_at: i64 = r.get(3)?;
        out.push(found(
            ItemKind::PlaylistChanged,
            rel_path.clone(),
            Detail::PlaylistChanged {
                rel_path,
                playlist: PlaylistId(playlist),
                playlist_name: r.get(2)?,
                changed_at,
            },
            Basis::new().int(Some(changed_at)),
        ));
    }
    Ok(out)
}

/// Entries of imported playlist files that matched no Song, grouped by Playlist (by
/// name, then file) in file order. Only while their Playlist exists. Based on the
/// entry's text.
fn unmatched_entries(conn: &Connection) -> rusqlite::Result<Vec<Found>> {
    let mut stmt = conn.prepare(
        "SELECT i.rel_path, i.playlist_id, p.name, u.ord, u.entry
         FROM playlist_import_unresolved u
         JOIN playlist_import i ON i.id = u.import_id
         JOIN playlist p ON p.id = i.playlist_id
         ORDER BY p.name COLLATE NOCASE, i.rel_path, u.ord",
    )?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let rel_path: String = r.get(0)?;
        let Ok(playlist) = uuid::Uuid::from_slice(&r.get::<_, Vec<u8>>(1)?) else {
            continue;
        };
        let ord: i64 = r.get(3)?;
        let ord = usize::try_from(ord).unwrap_or(0);
        let entry: String = r.get(4)?;
        out.push(found(
            ItemKind::UnmatchedEntry,
            unmatched_subject(&rel_path, ord),
            Detail::UnmatchedEntry {
                rel_path,
                playlist: PlaylistId(playlist),
                playlist_name: r.get(2)?,
                ord,
                entry: entry.clone(),
            },
            Basis::new().text(&entry),
        ));
    }
    Ok(out)
}

/// Songs the user added by hand, most recently added first. Based on the note and when
/// it was added, so editing the note or adding the Song again brings a dismissed one back.
fn by_hand(conn: &Connection) -> rusqlite::Result<Vec<Found>> {
    let mut stmt = conn.prepare(
        "SELECT song_id, note, added_at FROM crate_note ORDER BY added_at DESC, song_id",
    )?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let Some(song) = song_id(&r.get::<_, Vec<u8>>(0)?) else {
            continue;
        };
        let note: String = r.get(1)?;
        let added_at: i64 = r.get(2)?;
        let basis = Basis::new().text(&note).int(Some(added_at));
        out.push(found(
            ItemKind::ByHand,
            song.0.to_string(),
            Detail::ByHand {
                song,
                note,
                added_at,
            },
            basis,
        ));
    }
    Ok(out)
}

/// An unmatched entry's subject: its position, `:`, and the playlist file's path.
pub(super) fn unmatched_subject(rel_path: &str, ord: usize) -> String {
    format!("{ord}:{rel_path}")
}

/// The playlist file's path and the entry's position, from its subject.
pub(super) fn parse_unmatched_subject(subject: &str) -> Option<(&str, usize)> {
    let (ord, rel_path) = subject.split_once(':')?;
    Some((rel_path, ord.parse().ok()?))
}

/// Songs first seen after the first scan and not reviewed, newest first.
fn new_songs(conn: &Connection) -> rusqlite::Result<Vec<Found>> {
    let Some(first_scan) = first_scan_at(conn)? else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare(
        "SELECT id, first_seen_at FROM song
         WHERE first_seen_at > ?1 AND reviewed_at IS NULL AND status = 'present'
         ORDER BY first_seen_at DESC, rel_path, id",
    )?;
    let mut rows = stmt.query([first_scan])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let id: Vec<u8> = r.get(0)?;
        let Some(song) = song_id(&id) else {
            continue;
        };
        out.push(found(
            ItemKind::New,
            song.0.to_string(),
            Detail::Song { song },
            Basis::new().int(Some(r.get(1)?)),
        ));
    }
    Ok(out)
}

/// The Songs whose Tags were read: the ones gaps can be judged for.
const READ_SONGS: &str = "status = 'present' AND tags_state <> 'pending'";

/// Songs leaving checklist fields empty, by path.
fn tag_gaps(conn: &Connection, checklist: &[String]) -> rusqlite::Result<Vec<Found>> {
    // Fields looked up in the tag cache; TITLE, YEAR and COVER are special.
    let tag_fields: Vec<&str> = checklist
        .iter()
        .map(String::as_str)
        .filter(|f| !matches!(*f, "TITLE" | "YEAR" | "COVER"))
        .collect();
    if tag_fields.is_empty() && !checklist.iter().any(|f| f == "TITLE" || f == "YEAR") {
        return Ok(Vec::new());
    }
    let columns: String = (1..=tag_fields.len())
        .map(|i| {
            format!(
                ", EXISTS (SELECT 1 FROM tag WHERE song_id = s.id AND field = ?{i}
                           AND trim(value) <> '')"
            )
        })
        .collect();
    let mut stmt = conn.prepare(&format!(
        "SELECT id, rel_path, title, year, album IS NOT NULL AND trim(album) <> '',
                is_compilation {columns}
         FROM song s WHERE {READ_SONGS} ORDER BY rel_path, id"
    ))?;
    let mut rows = stmt.query(params_from_iter(&tag_fields))?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let id: Vec<u8> = r.get(0)?;
        let rel_path: String = r.get(1)?;
        let title: Option<String> = r.get(2)?;
        let year: Option<i64> = r.get(3)?;
        let has_album: bool = r.get(4)?;
        let is_compilation: bool = r.get(5)?;
        let mut present = HashSet::new();
        for (i, field) in tag_fields.iter().enumerate() {
            if r.get::<_, bool>(6 + i)? {
                present.insert(*field);
            }
        }
        let gaps = gaps_in(
            checklist,
            &GapFacts {
                rel_path: &rel_path,
                title: title.as_deref(),
                year,
                has_album,
                is_compilation,
            },
            |field| present.contains(field),
        );
        if gaps.is_empty() {
            continue;
        }
        let Some(song) = song_id(&id) else {
            continue;
        };
        let basis = Basis::new().text(&gaps.join("\u{1f}")).song_tags(&id);
        out.push(found(
            ItemKind::TagGap,
            song.0.to_string(),
            Detail::TagGap { song, fields: gaps },
            basis,
        ));
    }
    Ok(out)
}

/// What [`gaps_in`] needs to know about a file besides which Tags it has.
pub(crate) struct GapFacts<'a> {
    /// Root-relative path, or for a file not in the Library its name.
    pub(crate) rel_path: &'a str,
    pub(crate) title: Option<&'a str>,
    pub(crate) year: Option<i64>,
    pub(crate) has_album: bool,
    pub(crate) is_compilation: bool,
}

/// The fields on `checklist` a file leaves empty, in the checklist's order. `has` says
/// whether it has a non-blank value for a Tag field. `TITLE` is a gap when the Title is
/// only the file name, `YEAR` when no year can be read from `DATE` or `YEAR`; `COVER`
/// isn't judged here.
pub(crate) fn gaps_in(
    checklist: &[String],
    facts: &GapFacts<'_>,
    has: impl Fn(&str) -> bool,
) -> Vec<String> {
    checklist
        .iter()
        .filter(|field| match field.as_str() {
            "TITLE" => title_is_only_the_file_name(facts.title, facts.rel_path),
            "YEAR" => facts.year.is_none(),
            "COVER" => false,
            // An Album Artist only matters for a Song on an Album, and a compilation's
            // is "Various Artists".
            other => {
                !has(other)
                    && (other != "ALBUMARTIST" || (facts.has_album && !facts.is_compilation))
            }
        })
        .cloned()
        .collect()
}

/// True when a Song's Title is missing or is only its file name, as a player shows an
/// untagged file: the whole file name, or its name without the extension when that
/// starts with a track number ("01 Track", "3. Intro"). A Title that is merely the same
/// as a file named after it ("Hello" in `Hello.mp3`) is a real Title.
pub(crate) fn title_is_only_the_file_name(title: Option<&str>, rel_path: &str) -> bool {
    let Some(title) = title.map(str::trim).filter(|t| !t.is_empty()) else {
        return true;
    };
    let name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let title = fold(title);
    title == fold(name)
        || (title == fold(stem) && stem.trim_start().starts_with(|c: char| c.is_ascii_digit()))
}

/// Songs with no Album, by Title.
fn loose_tracks(conn: &Connection) -> rusqlite::Result<Vec<Found>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT id FROM song
         WHERE {READ_SONGS} AND (album IS NULL OR trim(album) = '')
         ORDER BY title COLLATE NOCASE, rel_path, id"
    ))?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let id: Vec<u8> = r.get(0)?;
        let Some(song) = song_id(&id) else {
            continue;
        };
        out.push(found(
            ItemKind::LooseTrack,
            song.0.to_string(),
            Detail::Song { song },
            Basis::new().song_tags(&id),
        ));
    }
    Ok(out)
}

/// The key two spellings share when they are variants of each other: folded (case,
/// accents), with `&` read as `and`, and with no whitespace at all.
pub fn variant_key(value: &str) -> String {
    fold(&fold(value).replace('&', " and "))
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// A spelling variant's subject: the field and the variant key. For an Album, the key
/// includes its folded Album Artist, so same-titled Albums of different Artists aren't
/// variants of each other.
pub(super) fn variant_subject(field: VariantField, key: &str) -> String {
    format!("{}:{key}", field.as_str())
}

/// Splits a subject from [`variant_subject`].
pub(crate) fn parse_variant_subject(subject: &str) -> Option<(VariantField, &str)> {
    let (field, key) = subject.split_once(':')?;
    Some((VariantField::parse(field)?, key))
}

/// Every spelling in use, with its Song count, by field and variant key.
pub(super) type Spellings = BTreeMap<(VariantField, String), Vec<Spelling>>;

pub(super) fn spellings(conn: &Connection) -> rusqlite::Result<Spellings> {
    let mut groups: Spellings = BTreeMap::new();
    {
        let mut stmt =
            conn.prepare("SELECT facet, value, count(*) FROM song_facet GROUP BY facet, value")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let facet: String = r.get(0)?;
            let Some(field) = VariantField::parse(&facet) else {
                continue;
            };
            let value: String = r.get(1)?;
            let songs: i64 = r.get(2)?;
            groups
                .entry((field, variant_key(&value)))
                .or_default()
                .push(Spelling {
                    value,
                    songs: usize::try_from(songs).unwrap_or(0),
                });
        }
    }
    {
        let mut stmt = conn.prepare(
            "SELECT album_key, album, count(*) FROM song
             WHERE album_key IS NOT NULL AND album IS NOT NULL
             GROUP BY album_key, album",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let album_key: String = r.get(0)?;
            let value: String = r.get(1)?;
            let songs: i64 = r.get(2)?;
            let artist = album_key.split('\u{1f}').next().unwrap_or("");
            let key = format!("{}\u{1f}{}", variant_key(artist), variant_key(&value));
            groups
                .entry((VariantField::Album, key))
                .or_default()
                .push(Spelling {
                    value,
                    songs: usize::try_from(songs).unwrap_or(0),
                });
        }
    }
    // Album rows were counted per Album; merge equal spellings.
    for list in groups.values_mut() {
        let mut merged: Vec<Spelling> = Vec::with_capacity(list.len());
        for s in list.drain(..) {
            match merged.iter_mut().find(|m| m.value == s.value) {
                Some(m) => m.songs += s.songs,
                None => merged.push(s),
            }
        }
        merged.sort_by(|a, b| b.songs.cmp(&a.songs).then_with(|| a.value.cmp(&b.value)));
        *list = merged;
    }
    Ok(groups)
}

fn spelling_variants(conn: &Connection) -> rusqlite::Result<Vec<Found>> {
    let mut out = Vec::new();
    for ((field, key), spellings) in spellings(conn)? {
        if spellings.len() < 2 || key.is_empty() {
            continue;
        }
        let mut values: Vec<&str> = spellings.iter().map(|s| s.value.as_str()).collect();
        values.sort_unstable();
        let basis = Basis::new().text(&values.join("\u{1f}"));
        out.push(found(
            ItemKind::SpellingVariant,
            variant_subject(field, &key),
            Detail::SpellingVariant { field, spellings },
            basis,
        ));
    }
    Ok(out)
}

/// The joiners in `value`, as spelled there, in [`JOINERS`] order.
pub fn joiners_in(value: &str) -> Vec<String> {
    let lower = value.to_ascii_lowercase();
    let mut out: Vec<String> = Vec::new();
    for joiner in JOINERS {
        if let Some(at) = lower.find(joiner) {
            // ASCII lower-casing keeps byte offsets.
            let spelled = value[at..at + joiner.len()].to_owned();
            if !out.contains(&spelled) {
                out.push(spelled);
            }
        }
    }
    out
}

/// A suspicious separator's subject: the Song, the Facet and the folded value.
pub(super) fn separator_subject(song: SongId, facet: Facet, value: &str) -> String {
    format!("{}:{}:{}", song.0, facet.as_str(), fold(value))
}

/// Facet values (after splitting) that still hold a joiner, by path. Split Exceptions
/// are kept whole on purpose, so they are never flagged; nor are Titles.
fn suspicious_separators(library: &Library) -> Result<Vec<Found>, CrateError> {
    let conn = library.conn();
    let exceptions: HashSet<String> = conn
        .prepare("SELECT value FROM split_exception")?
        .query_map([], |r| r.get::<_, String>(0))?
        .map(|v| v.map(|v| fold(&v)))
        .collect::<Result<_, _>>()?;
    let mut fields: HashMap<&'static str, (Facet, String)> = HashMap::new();
    for facet in Facet::ALL {
        fields.insert(facet.as_str(), (facet, facet_field(library, facet)?));
    }
    let likes: Vec<String> = JOINERS.iter().map(|j| format!("%{j}%")).collect();
    let filter = (1..=likes.len())
        .map(|i| format!("f.value LIKE ?{i}"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let mut stmt = conn.prepare(&format!(
        "SELECT f.song_id, f.facet, f.value, f.value_key FROM song_facet f
         JOIN song s ON s.id = f.song_id
         WHERE s.status = 'present' AND ({filter})
         ORDER BY s.rel_path, s.id, f.facet, f.ord"
    ))?;
    let mut rows = stmt.query(params_from_iter(&likes))?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let id: Vec<u8> = r.get(0)?;
        let facet_name: String = r.get(1)?;
        let value: String = r.get(2)?;
        let value_key: String = r.get(3)?;
        if exceptions.contains(&value_key) {
            continue;
        }
        let (Some(song), Some((facet, field))) = (song_id(&id), fields.get(facet_name.as_str()))
        else {
            continue;
        };
        let joiners = joiners_in(&value);
        if joiners.is_empty() {
            continue;
        }
        let basis = Basis::new().text(&value).song_tags(&id);
        out.push(found(
            ItemKind::SuspiciousSeparator,
            separator_subject(song, *facet, &value),
            Detail::SuspiciousSeparator {
                song,
                facet: *facet,
                field: field.clone(),
                value,
                joiners,
            },
            basis,
        ));
    }
    Ok(out)
}

/// Cloud-only Songs whose Tags no device has read, by path.
fn not_read_yet(conn: &Connection) -> rusqlite::Result<Vec<Found>> {
    let mut stmt = conn.prepare(
        "SELECT id, size, mtime FROM song
         WHERE status = 'present' AND is_cloud_only AND tags_state = 'pending'
         ORDER BY rel_path, id",
    )?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let Some(song) = song_id(&r.get::<_, Vec<u8>>(0)?) else {
            continue;
        };
        out.push(found(
            ItemKind::NotReadYet,
            song.0.to_string(),
            Detail::Song { song },
            Basis::new().int(r.get(1)?).int(r.get(2)?),
        ));
    }
    Ok(out)
}
