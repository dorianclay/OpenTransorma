//! Separators, Split Exceptions, and the Facets and Albums derived from the tag cache
//! (GLOSSARY.md: Separator, Split Exception, Facet, Album; docs/spec/library-database.md,
//! "What is stored vs. derived").
//!
//! **Stored** (user decisions): `separator_default` (the Library's Separators per Tag
//! field, in order; `ord` 0 is the one used to join values when writing), and
//! `separator_override` (a Song's own Separators for a field, replacing the default),
//! and `split_exception` (values never split).
//!
//! **Derived** (rebuildable at any time from `tag` and `song`):
//! - `song_facet`: each Song's Artists, Album Artists, Genres and Styles. Which Tag field
//!   feeds which Facet is a per-Library setting (`library_setting` key
//!   `facet_field.<facet>`), by default `ARTIST`, `ALBUMARTIST`, `GENRE` and `STYLE`.
//!   Values the file holds natively as several values are never split; others are split
//!   by [`Splitter`]. `value_key` is the [`fold`]ed value.
//! - `artist` (from Artist and Album Artist values), `genre`, `style`: one row per folded
//!   key, named by the spelling most Songs use (ties: the smallest).
//! - `song.album_key` and `album`: an Album is identified by its folded Album Artist and
//!   folded Album title ([`album_key`]). Compilations use the Album Artist
//!   [`VARIOUS_ARTISTS`]. When a Song has no Album Artist, its first Artist stands in, so
//!   an Album whose Songs only have Artist Tags still holds together. A Song with no Album
//!   Tag belongs to no Album (`album_key` is NULL): it is one of its Artists'
//!   **Singles & Loose Tracks** ([`loose_tracks`]).
//!
//! Derivation runs for each batch of Songs whose Tags were just read
//! ([`derive_songs`], called by the tag readers) and for the whole Library when
//! Separators, Split Exceptions or Facet fields change ([`rederive_all`]). Both bring
//! the search index ([`crate::search`]) up to date for the same Songs.
//!
//! Split Exceptions apply to every multi-value field, whichever field they were added
//! from: a name kept whole as an Artist is kept whole as an Album Artist too.

mod split;

use std::collections::{BTreeSet, HashMap};

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use uuid::Uuid;

pub use crate::fold::fold;
use crate::library::{Library, LibraryError};
use crate::queue::SongId;
pub use split::Splitter;

/// The Album Artist of every compilation.
pub const VARIOUS_ARTISTS: &str = "Various Artists";

/// What a field with no Separators of its own splits on (Mp3tag's multi-value marker).
pub const FALLBACK_SEPARATOR: &str = "\\\\";

/// The Separators a new Library starts with, per Tag field, in order. Seeded by the
/// schema migration that introduced Facets (`library/migration_facets.sql`).
///
/// Artists split on `, `, `, & ` and ` & ` (the longest match wins, so
/// `A, B, & C` gives three Artists); names such as "Earth, Wind & Fire" need a Split
/// Exception. Genres and Styles split on ` / ` and `; `, not on `, `, because some genre
/// names contain commas ("Folk, World, & Country"). Every list ends with `\\`.
pub const DEFAULT_SEPARATORS: &[(&str, &[&str])] = &[
    ("ARTIST", &[", ", ", & ", " & ", FALLBACK_SEPARATOR]),
    ("ALBUMARTIST", &[", ", ", & ", " & ", FALLBACK_SEPARATOR]),
    ("GENRE", &[" / ", "; ", FALLBACK_SEPARATOR]),
    ("STYLE", &[" / ", "; ", FALLBACK_SEPARATOR]),
];

/// A multi-value, tag-derived dimension of `song_facet`. (Albums are derived separately.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Facet {
    Artist,
    AlbumArtist,
    Genre,
    Style,
}

impl Facet {
    pub const ALL: [Facet; 4] = [
        Facet::Artist,
        Facet::AlbumArtist,
        Facet::Genre,
        Facet::Style,
    ];

    /// As stored in `song_facet.facet`.
    pub fn as_str(self) -> &'static str {
        match self {
            Facet::Artist => "artist",
            Facet::AlbumArtist => "album_artist",
            Facet::Genre => "genre",
            Facet::Style => "style",
        }
    }

    /// The Tag field that feeds this Facet unless the Library says otherwise.
    pub fn default_field(self) -> &'static str {
        match self {
            Facet::Artist => "ARTIST",
            Facet::AlbumArtist => "ALBUMARTIST",
            Facet::Genre => "GENRE",
            Facet::Style => "STYLE",
        }
    }

    /// The `library_setting` key naming the Tag field that feeds this Facet.
    pub fn setting_key(self) -> String {
        format!("facet_field.{}", self.as_str())
    }
}

/// A value never split, as added from a field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitException {
    pub field: String,
    pub value: String,
}

/// The key of an Album: folded Album Artist and folded Album title.
pub fn album_key(album_artist: &str, album: &str) -> String {
    format!("{}\u{1f}{}", fold(album_artist), fold(album))
}

// ---------------------------------------------------------------------------------------
// The Library's decisions

/// The Library's Separators for `field`, in order.
pub fn separators(library: &Library, field: &str) -> Result<Vec<String>, LibraryError> {
    let field = normalize_field(field);
    let list = default_separators(library.conn(), &field)?;
    Ok(if list.is_empty() {
        vec![FALLBACK_SEPARATOR.to_owned()]
    } else {
        list
    })
}

/// Replaces the Library's Separators for `field` (the first is used to join values when
/// writing Tags) and re-derives every Song. An empty list means `\\` only.
pub fn set_separators(
    library: &Library,
    field: &str,
    separators: &[&str],
) -> Result<(), LibraryError> {
    library.require_read_write()?;
    let field = normalize_field(field);
    let tx = library.conn().unchecked_transaction()?;
    tx.execute("DELETE FROM separator_default WHERE field = ?1", [&field])?;
    for (ord, separator) in separators.iter().filter(|s| !s.is_empty()).enumerate() {
        tx.execute(
            "INSERT OR IGNORE INTO separator_default (field, ord, separator) VALUES (?1, ?2, ?3)",
            params![field, ord as i64, separator],
        )?;
    }
    rederive_all_in(&tx)?;
    tx.commit()?;
    Ok(())
}

/// A Song's own Separators for `field`, if it overrides the Library's.
pub fn song_separators(
    library: &Library,
    song: SongId,
    field: &str,
) -> Result<Option<Vec<String>>, LibraryError> {
    let list = overrides(library.conn(), song.0.as_bytes())?
        .remove(&normalize_field(field))
        .filter(|l| !l.is_empty());
    Ok(list)
}

/// Sets a Song's own Separators for `field`, or with `None` (or an empty list) goes
/// back to the Library's, and re-derives that Song.
pub fn set_song_separators(
    library: &Library,
    song: SongId,
    field: &str,
    separators: Option<&[&str]>,
) -> Result<(), LibraryError> {
    library.require_read_write()?;
    let field = normalize_field(field);
    let id = song.0.as_bytes().to_vec();
    let tx = library.conn().unchecked_transaction()?;
    tx.execute(
        "DELETE FROM separator_override WHERE song_id = ?1 AND field = ?2",
        params![id, field],
    )?;
    for separator in separators.unwrap_or_default() {
        if !separator.is_empty() {
            tx.execute(
                "INSERT OR IGNORE INTO separator_override (song_id, field, separator)
                 VALUES (?1, ?2, ?3)",
                params![id, field, separator],
            )?;
        }
    }
    derive_songs(&tx, &[id])?;
    tx.commit()?;
    Ok(())
}

/// The Library's Split Exceptions.
pub fn split_exceptions(library: &Library) -> Result<Vec<SplitException>, LibraryError> {
    let mut stmt = library
        .conn()
        .prepare("SELECT field, value FROM split_exception ORDER BY field, value")?;
    let rows = stmt.query_map([], |r| {
        Ok(SplitException {
            field: r.get(0)?,
            value: r.get(1)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Never splits `value` again (e.g. "Tyler, The Creator"), and re-derives every Song.
/// Returns false if the value (compared folded) already was a Split Exception.
pub fn add_split_exception(
    library: &Library,
    field: &str,
    value: &str,
) -> Result<bool, LibraryError> {
    library.require_read_write()?;
    let value = value.trim();
    let key = fold(value);
    if key.is_empty()
        || split_exceptions(library)?
            .iter()
            .any(|e| fold(&e.value) == key)
    {
        return Ok(false);
    }
    let tx = library.conn().unchecked_transaction()?;
    tx.execute(
        "INSERT INTO split_exception (field, value) VALUES (?1, ?2)",
        params![normalize_field(field), value],
    )?;
    rederive_all_in(&tx)?;
    tx.commit()?;
    Ok(true)
}

/// Removes a Split Exception (compared folded, from any field) and re-derives every
/// Song. Returns false if there was none.
pub fn remove_split_exception(library: &Library, value: &str) -> Result<bool, LibraryError> {
    library.require_read_write()?;
    let key = fold(value);
    let doomed: Vec<_> = split_exceptions(library)?
        .into_iter()
        .filter(|e| fold(&e.value) == key)
        .collect();
    if doomed.is_empty() {
        return Ok(false);
    }
    let tx = library.conn().unchecked_transaction()?;
    for e in &doomed {
        tx.execute(
            "DELETE FROM split_exception WHERE field = ?1 AND value = ?2",
            params![e.field, e.value],
        )?;
    }
    rederive_all_in(&tx)?;
    tx.commit()?;
    Ok(true)
}

/// The Tag field that feeds `facet`.
pub fn facet_field(library: &Library, facet: Facet) -> Result<String, LibraryError> {
    Ok(facet_field_in(library.conn(), facet)?)
}

/// Chooses the Tag field that feeds `facet` and re-derives every Song.
pub fn set_facet_field(library: &Library, facet: Facet, field: &str) -> Result<(), LibraryError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    tx.execute(
        "INSERT INTO library_setting (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![facet.setting_key(), normalize_field(field)],
    )?;
    rederive_all_in(&tx)?;
    tx.commit()?;
    Ok(())
}

/// Re-derives every Song's Facets and Album, and the Artists, Genres, Styles and Albums.
pub fn rederive_all(library: &Library) -> Result<(), LibraryError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    rederive_all_in(&tx)?;
    tx.commit()?;
    Ok(())
}

/// The Songs of an Artist (by folded key, as Artist or Album Artist) that have no Album:
/// their Singles & Loose Tracks, ordered by title.
pub fn loose_tracks(library: &Library, artist_key: &str) -> Result<Vec<SongId>, LibraryError> {
    let mut stmt = library.conn().prepare(
        "SELECT id FROM song
         WHERE album_key IS NULL
           AND id IN (SELECT song_id FROM song_facet
                      WHERE facet IN ('artist', 'album_artist') AND value_key = ?1)
         ORDER BY title COLLATE NOCASE, rel_path",
    )?;
    let rows = stmt.query_map([artist_key], |r| r.get::<_, Vec<u8>>(0))?;
    let mut songs = Vec::new();
    for id in rows {
        if let Ok(uuid) = Uuid::from_slice(&id?) {
            songs.push(SongId(uuid));
        }
    }
    Ok(songs)
}

// ---------------------------------------------------------------------------------------
// Derivation

/// Re-derives the Facets and Album of the given Songs (whose Tags just changed) and the
/// Artists, Genres, Styles and Albums they were or are part of. Runs inside the
/// caller's transaction.
pub(crate) fn derive_songs(conn: &Connection, song_ids: &[Vec<u8>]) -> rusqlite::Result<()> {
    if song_ids.is_empty() {
        return Ok(());
    }
    let rules = Rules::load(conn)?;
    let mut touched = Touched::default();
    let mut old_facets =
        conn.prepare_cached("SELECT facet, value_key FROM song_facet WHERE song_id = ?1")?;
    let mut clear = conn.prepare_cached("DELETE FROM song_facet WHERE song_id = ?1")?;
    let mut tags = conn.prepare_cached(
        "SELECT field, value, native_multi FROM tag WHERE song_id = ?1 ORDER BY field, ord",
    )?;
    let mut song = conn.prepare_cached(
        "SELECT album, album_artist, is_compilation, album_key FROM song WHERE id = ?1",
    )?;
    for id in song_ids {
        let old = old_facets.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))?;
        for row in old {
            let (facet, key) = row?;
            touched.add(&facet, key);
        }
        clear.execute([id])?;
        let rows: Vec<TagRow> = tags
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let facets = rules.song_facets(&rows, &overrides(conn, id)?);
        let first_artist = write_facets(conn, id, &facets, &mut touched)?;

        let Some((album, album_artist, is_compilation, old_key)) = song
            .query_row([id], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })
            .optional()?
        else {
            continue;
        };
        let new_key = album_identity(
            album.as_deref(),
            album_artist.as_deref(),
            is_compilation,
            first_artist.as_deref(),
        )
        .map(|a| a.key);
        if new_key != old_key {
            set_album_key(conn, id, new_key.as_deref())?;
        }
        touched.albums.extend(old_key);
        touched.albums.extend(new_key);
    }
    refresh_entities(conn, Some(&touched))?;
    crate::search::index_songs(conn, song_ids)
}

/// Deletes Songs and refreshes the Artists, Genres, Styles and Albums they were part of,
/// inside the caller's transaction. Deleting a `song` row cascades to its `song_facet`
/// rows, so the entities derived from them would otherwise be left without Songs until
/// the next full re-derive: every Song deletion goes through here.
pub(crate) fn delete_songs(conn: &Connection, song_ids: &[Vec<u8>]) -> rusqlite::Result<()> {
    if song_ids.is_empty() {
        return Ok(());
    }
    let mut touched = Touched::default();
    let mut facets =
        conn.prepare_cached("SELECT facet, value_key FROM song_facet WHERE song_id = ?1")?;
    let mut album = conn.prepare_cached("SELECT album_key FROM song WHERE id = ?1")?;
    let mut delete = conn.prepare_cached("DELETE FROM song WHERE id = ?1")?;
    for id in song_ids {
        for row in facets.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))? {
            let (facet, key) = row?;
            touched.add(&facet, key);
        }
        let key: Option<Option<String>> = album.query_row([id], |r| r.get(0)).optional()?;
        touched.albums.extend(key.flatten());
        delete.execute([id])?;
    }
    refresh_entities(conn, Some(&touched))
}

/// Re-derives everything, inside the caller's transaction.
pub(crate) fn rederive_all_in(conn: &Connection) -> rusqlite::Result<()> {
    let rules = Rules::load(conn)?;
    let mut all_overrides: HashMap<Vec<u8>, Overrides> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT song_id, field, separator FROM separator_override ORDER BY song_id, field",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?, r.get(2)?))
        })?;
        for row in rows {
            let (id, field, separator) = row?;
            all_overrides
                .entry(id)
                .or_default()
                .entry(field)
                .or_default()
                .push(separator);
        }
    }

    conn.execute("DELETE FROM song_facet", [])?;
    let mut first_artists: HashMap<Vec<u8>, String> = HashMap::new();
    {
        let fields: BTreeSet<&str> = rules.fields.iter().map(|(_, f)| f.as_str()).collect();
        let fields: Vec<&str> = fields.into_iter().collect();
        let placeholders = vec!["?"; fields.len()].join(", ");
        let mut stmt = conn.prepare(&format!(
            "SELECT song_id, field, value, native_multi FROM tag
             WHERE field IN ({placeholders}) ORDER BY song_id, field, ord"
        ))?;
        let mut rows = stmt.query(rusqlite::params_from_iter(&fields))?;
        let no_overrides = Overrides::new();
        let mut current: Option<Vec<u8>> = None;
        let mut song_tags: Vec<TagRow> = Vec::new();
        let mut finish = |id: &[u8], song_tags: &[TagRow]| -> rusqlite::Result<()> {
            let overrides = all_overrides.get(id).unwrap_or(&no_overrides);
            let facets = rules.song_facets(song_tags, overrides);
            if let Some(first) = write_facets(conn, id, &facets, &mut Touched::default())? {
                first_artists.insert(id.to_vec(), first);
            }
            Ok(())
        };
        while let Some(row) = rows.next()? {
            let id: Vec<u8> = row.get(0)?;
            if current.as_ref() != Some(&id) {
                if let Some(done) = current.take() {
                    finish(&done, &song_tags)?;
                }
                song_tags.clear();
                current = Some(id);
            }
            song_tags.push((row.get(1)?, row.get(2)?, row.get(3)?));
        }
        if let Some(done) = current {
            finish(&done, &song_tags)?;
        }
    }

    // (id, album, album_artist, is_compilation, album_key)
    type SongAlbum = (
        Vec<u8>,
        Option<String>,
        Option<String>,
        bool,
        Option<String>,
    );
    let songs: Vec<SongAlbum> = conn
        .prepare("SELECT id, album, album_artist, is_compilation, album_key FROM song")?
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<Result<_, _>>()?;
    for (id, album, album_artist, is_compilation, old_key) in songs {
        let new_key = album_identity(
            album.as_deref(),
            album_artist.as_deref(),
            is_compilation,
            first_artists.get(&id).map(String::as_str),
        )
        .map(|a| a.key);
        if new_key != old_key {
            set_album_key(conn, &id, new_key.as_deref())?;
        }
    }
    refresh_entities(conn, None)?;
    crate::search::rebuild(conn)
}

/// `(field, value, native_multi)` from `tag`.
type TagRow = (String, String, bool);
/// A Song's own Separators, per field.
type Overrides = HashMap<String, Vec<String>>;

/// Everything derivation needs to know about the Library's decisions.
struct Rules {
    fields: Vec<(Facet, String)>,
    /// The Library's Splitter per field that feeds a Facet.
    splitters: HashMap<String, Splitter>,
    exceptions: Vec<String>,
}

impl Rules {
    fn load(conn: &Connection) -> rusqlite::Result<Self> {
        let fields = Facet::ALL
            .iter()
            .map(|&facet| Ok((facet, facet_field_in(conn, facet)?)))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let exceptions: Vec<String> = conn
            .prepare("SELECT value FROM split_exception")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut splitters = HashMap::new();
        for (_, field) in &fields {
            let mut separators = default_separators(conn, field)?;
            if separators.is_empty() {
                separators.push(FALLBACK_SEPARATOR.to_owned());
            }
            splitters.insert(field.clone(), Splitter::new(&separators, &exceptions));
        }
        Ok(Self {
            fields,
            splitters,
            exceptions,
        })
    }

    /// A Song's values per Facet, from its Tags (sorted by field, then order).
    fn song_facets(&self, tags: &[TagRow], overrides: &Overrides) -> Vec<(Facet, Vec<String>)> {
        self.fields
            .iter()
            .map(|(facet, field)| {
                let rows: Vec<&TagRow> = tags.iter().filter(|t| &t.0 == field).collect();
                let values: Vec<&str> = rows.iter().map(|t| t.1.as_str()).collect();
                let native_multi = rows.iter().any(|t| t.2);
                let values = match overrides.get(field).filter(|o| !o.is_empty()) {
                    Some(own) => Splitter::new(own, &self.exceptions).values(&values, native_multi),
                    None => self.splitters[field].values(&values, native_multi),
                };
                (*facet, values)
            })
            .collect()
    }
}

/// Writes a Song's `song_facet` rows (the old ones must be gone) and returns its first
/// Artist.
fn write_facets(
    conn: &Connection,
    id: &[u8],
    facets: &[(Facet, Vec<String>)],
    touched: &mut Touched,
) -> rusqlite::Result<Option<String>> {
    let mut insert = conn.prepare_cached(
        "INSERT INTO song_facet (song_id, facet, ord, value_key, value) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    let mut first_artist = None;
    for (facet, values) in facets {
        for (ord, value) in values.iter().enumerate() {
            let key = fold(value);
            insert.execute(params![id, facet.as_str(), ord as i64, key, value])?;
            touched.add(facet.as_str(), key);
        }
        if *facet == Facet::Artist {
            first_artist = values.first().cloned();
        }
    }
    Ok(first_artist)
}

fn set_album_key(conn: &Connection, id: &[u8], key: Option<&str>) -> rusqlite::Result<()> {
    conn.prepare_cached("UPDATE song SET album_key = ?2 WHERE id = ?1")?
        .execute(params![id, key])?;
    Ok(())
}

/// Which Album a Song is on, and how that Album is named.
struct AlbumIdentity {
    key: String,
    title: String,
    album_artist: String,
}

fn album_identity(
    album: Option<&str>,
    album_artist: Option<&str>,
    is_compilation: bool,
    first_artist: Option<&str>,
) -> Option<AlbumIdentity> {
    let title = album.map(str::trim).filter(|a| !a.is_empty())?;
    let album_artist = if is_compilation {
        VARIOUS_ARTISTS
    } else {
        album_artist
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .or(first_artist)
            .unwrap_or("")
    };
    Some(AlbumIdentity {
        key: album_key(album_artist, title),
        title: title.to_owned(),
        album_artist: album_artist.to_owned(),
    })
}

/// Derived keys whose entity rows need refreshing.
#[derive(Debug, Default)]
struct Touched {
    artists: BTreeSet<String>,
    genres: BTreeSet<String>,
    styles: BTreeSet<String>,
    albums: BTreeSet<String>,
}

impl Touched {
    fn add(&mut self, facet: &str, key: String) {
        match facet {
            "artist" | "album_artist" => self.artists.insert(key),
            "genre" => self.genres.insert(key),
            "style" => self.styles.insert(key),
            _ => false,
        };
    }
}

/// Rebuilds the `artist`, `genre`, `style` and `album` rows for the touched keys, or all
/// of them.
fn refresh_entities(conn: &Connection, touched: Option<&Touched>) -> rusqlite::Result<()> {
    let tables: [(&str, &str, Option<&BTreeSet<String>>); 3] = [
        (
            "artist",
            "'artist', 'album_artist'",
            touched.map(|t| &t.artists),
        ),
        ("genre", "'genre'", touched.map(|t| &t.genres)),
        ("style", "'style'", touched.map(|t| &t.styles)),
    ];
    for (table, facets, keys) in tables {
        // The spelling most Songs use names the entity (ties: the smallest).
        let pick = |filter: &str| {
            format!(
                "INSERT INTO {table} (key, name)
                 SELECT value_key, value FROM (
                     SELECT value_key, value, row_number() OVER (
                         PARTITION BY value_key ORDER BY count(*) DESC, value
                     ) AS rank
                     FROM song_facet WHERE facet IN ({facets}) {filter}
                     GROUP BY value_key, value
                 ) WHERE rank = 1"
            )
        };
        match keys {
            None => {
                conn.execute(&format!("DELETE FROM {table}"), [])?;
                conn.execute(&pick(""), [])?;
            }
            Some(keys) => {
                let mut delete =
                    conn.prepare_cached(&format!("DELETE FROM {table} WHERE key = ?1"))?;
                let mut insert = conn.prepare_cached(&pick("AND value_key = ?1"))?;
                for key in keys {
                    delete.execute([key])?;
                    insert.execute([key])?;
                }
            }
        }
    }
    refresh_albums(conn, touched.map(|t| &t.albums))
}

fn refresh_albums(conn: &Connection, keys: Option<&BTreeSet<String>>) -> rusqlite::Result<()> {
    const SONGS: &str = "SELECT s.album_key, s.album, s.album_artist, s.is_compilation,
               (SELECT value FROM song_facet f
                WHERE f.song_id = s.id AND f.facet = 'artist' AND f.ord = 0)
        FROM song s";
    type Row = (String, Option<String>, Option<String>, bool, Option<String>);
    let read = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Row> {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
    };
    let mut groups: Vec<(String, Vec<Row>)> = Vec::new();
    let mut push = |row: Row| match groups.last_mut() {
        Some((key, rows)) if *key == row.0 => rows.push(row),
        _ => groups.push((row.0.clone(), vec![row])),
    };
    match keys {
        None => {
            conn.execute("DELETE FROM album", [])?;
            let mut stmt = conn.prepare(&format!(
                "{SONGS} WHERE s.album_key IS NOT NULL ORDER BY s.album_key"
            ))?;
            for row in stmt.query_map([], read)? {
                push(row?);
            }
        }
        Some(keys) => {
            let mut delete = conn.prepare_cached("DELETE FROM album WHERE key = ?1")?;
            let mut stmt = conn.prepare_cached(&format!("{SONGS} WHERE s.album_key = ?1"))?;
            for key in keys {
                delete.execute([key])?;
                for row in stmt.query_map([key], read)? {
                    push(row?);
                }
            }
        }
    }

    let mut insert = conn.prepare_cached(
        "INSERT INTO album (key, title, album_artist, is_compilation) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for (key, rows) in groups {
        let mut names: HashMap<(String, String), usize> = HashMap::new();
        let mut is_compilation = false;
        for (_, album, album_artist, compilation, first_artist) in &rows {
            is_compilation |= compilation;
            if let Some(a) = album_identity(
                album.as_deref(),
                album_artist.as_deref(),
                *compilation,
                first_artist.as_deref(),
            ) {
                *names.entry((a.title, a.album_artist)).or_default() += 1;
            }
        }
        // The spelling most Songs use names the Album (ties: the smallest).
        let Some(((title, album_artist), _)) = names
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        else {
            continue;
        };
        insert.execute(params![key, title, album_artist, is_compilation])?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Reading the decisions

/// Tag field names are stored upper-case, like the tag cache.
fn normalize_field(field: &str) -> String {
    field.trim().to_uppercase()
}

fn default_separators(conn: &Connection, field: &str) -> rusqlite::Result<Vec<String>> {
    conn.prepare_cached("SELECT separator FROM separator_default WHERE field = ?1 ORDER BY ord")?
        .query_map([field], |r| r.get(0))?
        .collect()
}

fn overrides(conn: &Connection, song_id: &[u8]) -> rusqlite::Result<Overrides> {
    let mut stmt = conn.prepare_cached(
        "SELECT field, separator FROM separator_override WHERE song_id = ?1 ORDER BY field",
    )?;
    let mut overrides = Overrides::new();
    for row in stmt.query_map([song_id], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))? {
        let (field, separator) = row?;
        overrides.entry(field).or_default().push(separator);
    }
    Ok(overrides)
}

pub(crate) fn facet_field_in(conn: &Connection, facet: Facet) -> rusqlite::Result<String> {
    let field: Option<String> = conn
        .query_row(
            "SELECT value FROM library_setting WHERE key = ?1",
            [facet.setting_key()],
            |r| r.get(0),
        )
        .optional()?;
    Ok(field
        .map(|f| normalize_field(&f))
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| facet.default_field().to_owned()))
}

#[cfg(test)]
mod tests;
