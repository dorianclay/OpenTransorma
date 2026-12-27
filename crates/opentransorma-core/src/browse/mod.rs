//! Browsing the Library (docs/spec/browse.md): the Home shelves, the Artist, Album,
//! Genre and Style grids, and the Artist, Album, Genre, Style and Song pages.
//!
//! Everything here is read from the derived Facet tables ([`crate::facets`]) and the
//! `song` table, never from files. Lists that can grow with the Library (the grids and
//! a Genre's or Style's Songs) are read a page at a time; the others are small (an
//! Album's Songs, an Artist's Albums).
//!
//! **Cloud-only Songs that haven't been read** (`tags_state = 'pending'`) never appear
//! here: their Tags aren't known, so they belong to no Facet. They are listed only by
//! the Files view ([`crate::library::songs`]) and can be opened on their Song page.
//! Which entities are shown, and every list of Songs, also checks it ([`KNOWN`]), so a
//! Song waiting for its Tags can't show up through derived rows left over from an
//! earlier read. Song counts on tiles are read from the Facet index alone, which is
//! what keeps a grid page fast; a Song only has Facet rows once its Tags are known.
//!
//! Pages are addressed by name, as jump-links name them: an Artist, Genre or Style by
//! its name, an Album by Album Artist and title. Names are compared [`fold`]ed, as the
//! Facet keys are.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde::{Deserialize, Serialize};

use crate::facets::{self, Facet, Splitter, album_key, fold};
use crate::library::songs::{ROW_COLUMNS, SongRow, row, song_id};
use crate::library::{Library, LibraryError};
use crate::now_playing::{self, SongDetails};
use crate::queue::{QueueSong, QueueSource, SongId};
use crate::recordings;

mod info;

pub use info::{EntityInfo, FormatCount, Names, info};

/// A Song whose Tags are known: read, or cached and stale. Use with `song` named `song`.
const KNOWN: &str = "song.tags_state <> 'pending'";

/// How many tiles a Home shelf holds.
pub const SHELF: usize = 12;
/// How many Artists a Genre's or Style's page names.
pub const TOP_ARTISTS: usize = 24;

/// A grid of the Browse tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Grid {
    Artists,
    Albums,
    Genres,
    Styles,
}

/// A Genre or a Style: the Facets with a page of their own besides Artists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tagged {
    Genre,
    Style,
}

impl Tagged {
    fn facet(self) -> Facet {
        match self {
            Tagged::Genre => Facet::Genre,
            Tagged::Style => Facet::Style,
        }
    }

    fn grid(self) -> Grid {
        match self {
            Tagged::Genre => Grid::Genres,
            Tagged::Style => Grid::Styles,
        }
    }
}

/// One tile of a grid or shelf: an Artist, Genre or Style, or an Album.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tile {
    /// The Artist's, Genre's or Style's name, or the Album's title.
    pub name: String,
    pub key: String,
    /// Albums only.
    pub album_artist: Option<String>,
    /// Albums only: the earliest year its Songs are tagged with.
    pub year: Option<i64>,
    /// How many Songs (whose Tags are known) it has.
    pub songs: usize,
    /// Albums only: the Song whose embedded artwork stands for it (a local one if any).
    pub cover: Option<SongId>,
}

/// The Home tab's shelves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Home {
    /// Albums, the one with the most recently found Song first.
    pub recently_added: Vec<Tile>,
    /// Albums, the one played most recently first.
    pub recently_played: Vec<Tile>,
    /// Genres with the most Songs first.
    pub genres: Vec<Tile>,
}

/// An Artist's page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistView {
    pub name: String,
    pub key: String,
    pub songs: usize,
    /// Albums whose Album Artist they are, by year (undated last), then title.
    pub albums: Vec<Tile>,
    /// Other Albums with Songs of theirs (compilations, features), in the same order.
    pub appears_on: Vec<Tile>,
    /// Their Songs with no Album, by title.
    pub loose_tracks: Vec<SongRow>,
}

/// An Album's page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumView {
    pub key: String,
    pub title: String,
    pub album_artist: String,
    pub is_compilation: bool,
    pub year: Option<i64>,
    pub duration_ms: i64,
    pub cover: Option<SongId>,
    /// By disc, then track, then title.
    pub songs: Vec<SongRow>,
}

/// A Genre's or Style's page. Its Songs are read a page at a time ([`tagged_songs`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaggedView {
    pub name: String,
    pub key: String,
    pub songs: usize,
    /// The Artists with the most Songs in it, at most [`TOP_ARTISTS`].
    pub artists: Vec<Tile>,
}

/// A Song's page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SongView {
    pub details: SongDetails,
    /// Every Album its Recording appears on, its own first.
    pub appears_on: Vec<Tile>,
    /// The other Songs of its Recording.
    pub copies: Vec<SongRow>,
    /// Other versions of it (#129): Songs of the Recordings version-linked to its own.
    pub versions: Vec<VersionRow>,
}

/// Another version of a Song, as its page lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionRow {
    pub song: SongRow,
    /// Its version label ("Extended Mix"), or `None`.
    pub label: Option<String>,
    /// The Album it is on (to jump to), or `None`.
    pub album: Option<crate::now_playing::AlbumRef>,
    /// Linked to this Song's Recording directly, so the page can unlink it.
    pub linked: bool,
}

// ---------------------------------------------------------------------------------------
// Grids

/// How many tiles a grid has.
pub fn grid_count(library: &Library, grid: Grid) -> Result<usize, LibraryError> {
    let (table, has_songs) = grid_table(grid);
    Ok(library.conn().query_row(
        &format!("SELECT count(*) FROM {table} WHERE {has_songs}"),
        [],
        |r| r.get::<_, i64>(0).map(|n| n as usize),
    )?)
}

/// `limit` tiles of a grid from `offset`. Artists, Genres and Styles are by name,
/// Albums by title then Album Artist.
pub fn grid_page(
    library: &Library,
    grid: Grid,
    offset: usize,
    limit: usize,
) -> Result<Vec<Tile>, LibraryError> {
    let conn = library.conn();
    let (table, has_songs) = grid_table(grid);
    let order = match grid {
        Grid::Albums => "title COLLATE NOCASE, album_artist COLLATE NOCASE, key",
        _ => "name COLLATE NOCASE, key",
    };
    let keys: Vec<String> = conn
        .prepare_cached(&format!(
            "SELECT key FROM {table} WHERE {has_songs} ORDER BY {order} LIMIT ?1 OFFSET ?2"
        ))?
        .query_map(params![n(limit), n(offset)], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    match grid {
        Grid::Albums => album_tiles(conn, &keys),
        Grid::Artists => facet_tiles(conn, "artist", ARTIST_FACETS, &keys),
        Grid::Genres => facet_tiles(conn, "genre", "'genre'", &keys),
        Grid::Styles => facet_tiles(conn, "style", "'style'", &keys),
    }
}

const ARTIST_FACETS: &str = "'artist', 'album_artist'";

/// Whether a `song` is one of the Artist's whose key is `?1`: theirs as Artist or Album
/// Artist, or on an Album whose Album Artist they are.
const ARTIST_SONGS: &str = "(song.id IN (SELECT song_id FROM song_facet
                   WHERE facet IN ('artist', 'album_artist') AND value_key = ?1)
      OR (song.album_key >= ?1 || char(31) AND song.album_key < ?1 || char(32)))";

/// The table behind a grid, and the condition that keeps only its entities with Songs
/// whose Tags are known.
fn grid_table(grid: Grid) -> (&'static str, String) {
    let facet_exists = |table: &str, facets: &str| {
        format!(
            "EXISTS (SELECT 1 FROM song_facet f JOIN song ON song.id = f.song_id
                     WHERE f.facet IN ({facets}) AND f.value_key = {table}.key AND {KNOWN})"
        )
    };
    match grid {
        Grid::Artists => ("artist", facet_exists("artist", ARTIST_FACETS)),
        Grid::Genres => ("genre", facet_exists("genre", "'genre'")),
        Grid::Styles => ("style", facet_exists("style", "'style'")),
        Grid::Albums => (
            "album",
            format!("EXISTS (SELECT 1 FROM song WHERE song.album_key = album.key AND {KNOWN})"),
        ),
    }
}

/// Tiles for Artists, Genres or Styles, in the order of `keys`.
fn facet_tiles(
    conn: &Connection,
    table: &str,
    facets: &str,
    keys: &[String],
) -> Result<Vec<Tile>, LibraryError> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT name,
                (SELECT count(DISTINCT f.song_id) FROM song_facet f
                 WHERE f.facet IN ({facets}) AND f.value_key = {table}.key)
         FROM {table} WHERE key = ?1"
    ))?;
    let mut tiles = Vec::with_capacity(keys.len());
    for key in keys {
        let found = stmt
            .query_row([key], |r| {
                Ok(Tile {
                    name: r.get(0)?,
                    key: key.clone(),
                    album_artist: None,
                    year: None,
                    songs: r.get::<_, i64>(1)? as usize,
                    cover: None,
                })
            })
            .optional()?;
        tiles.extend(found);
    }
    Ok(tiles)
}

/// Tiles for Albums, in the order of `keys`.
fn album_tiles(conn: &Connection, keys: &[String]) -> Result<Vec<Tile>, LibraryError> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT title, album_artist,
                (SELECT min(year) FROM song WHERE song.album_key = album.key AND {KNOWN}
                 AND year > 0),
                (SELECT count(*) FROM song WHERE song.album_key = album.key AND {KNOWN}),
                (SELECT id FROM song WHERE song.album_key = album.key AND {KNOWN}
                 ORDER BY (status = 'present' AND NOT is_cloud_only) DESC,
                          disc_no IS NULL, disc_no, track_no IS NULL, track_no, rel_path
                 LIMIT 1)
         FROM album WHERE key = ?1"
    ))?;
    let mut tiles = Vec::with_capacity(keys.len());
    for key in keys {
        let found = stmt
            .query_row([key], |r| {
                Ok(Tile {
                    name: r.get(0)?,
                    key: key.clone(),
                    album_artist: Some(r.get(1)?),
                    year: r.get(2)?,
                    songs: r.get::<_, i64>(3)? as usize,
                    cover: r.get::<_, Option<Vec<u8>>>(4)?.map(song_id).transpose()?,
                })
            })
            .optional()?;
        tiles.extend(found.filter(|t| t.songs > 0));
    }
    Ok(tiles)
}

// ---------------------------------------------------------------------------------------
// Home

/// The Home tab's shelves.
pub fn home(library: &Library) -> Result<Home, LibraryError> {
    let conn = library.conn();
    // Song ids are UUID v7, so newest first is the order Songs were first found in.
    // Only the newest few thousand Songs are looked at: the Library is never read whole.
    let added = first_albums(
        conn,
        &format!(
            "SELECT song.album_key FROM song
             WHERE song.album_key IS NOT NULL AND {KNOWN}
             ORDER BY song.id DESC LIMIT 5000"
        ),
    )?;
    // Likewise the newest Plays.
    let played = first_albums(
        conn,
        &format!(
            "SELECT song.album_key FROM play JOIN song ON song.id = play.song_id
             WHERE song.album_key IS NOT NULL AND {KNOWN}
             ORDER BY play.started_at DESC LIMIT 5000"
        ),
    )?;
    let genres: Vec<String> = conn
        .prepare_cached(&format!(
            "SELECT f.value_key FROM song_facet f WHERE f.facet = 'genre'
             GROUP BY f.value_key
             HAVING EXISTS (SELECT 1 FROM song_facet g JOIN song ON song.id = g.song_id
                            WHERE g.facet = 'genre' AND g.value_key = f.value_key AND {KNOWN})
             ORDER BY count(DISTINCT f.song_id) DESC, f.value_key LIMIT ?1"
        ))?
        .query_map([n(SHELF)], |r| r.get(0))?
        .collect::<Result<_, _>>()?;

    Ok(Home {
        recently_added: album_tiles(conn, &added)?,
        recently_played: album_tiles(conn, &played)?,
        genres: facet_tiles(conn, "genre", "'genre'", &genres)?,
    })
}

/// The first [`SHELF`] different Album keys a query gives.
fn first_albums(conn: &Connection, query: &str) -> Result<Vec<String>, LibraryError> {
    let mut stmt = conn.prepare_cached(query)?;
    let mut rows = stmt.query([])?;
    let mut seen = HashSet::new();
    let mut albums = Vec::new();
    while albums.len() < SHELF
        && let Some(r) = rows.next()?
    {
        let key: String = r.get(0)?;
        if seen.insert(key.clone()) {
            albums.push(key);
        }
    }
    Ok(albums)
}

// ---------------------------------------------------------------------------------------
// Artists

/// An Artist's key from a name, as a jump-link gives it. A link made from a whole
/// Artist Tag ("A, B") finds the first Artist in it when no Artist has that name.
pub fn artist_key(library: &Library, name: &str) -> Result<Option<String>, LibraryError> {
    let conn = library.conn();
    let exists = |key: &str| -> Result<bool, LibraryError> {
        let artist: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM artist WHERE key = ?1)",
            [key],
            |r| r.get(0),
        )?;
        let album_artist: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM album
                            WHERE key >= ?1 || char(31) AND key < ?1 || char(32))",
            [key],
            |r| r.get(0),
        )?;
        Ok(artist || album_artist)
    };
    let key = fold(name);
    if exists(&key)? {
        return Ok(Some(key));
    }
    let field = facets::facet_field(library, Facet::Artist)?;
    let separators = facets::separators(library, &field)?;
    let exceptions: Vec<String> = facets::split_exceptions(library)?
        .into_iter()
        .map(|e| e.value)
        .collect();
    let first = Splitter::new(&separators, &exceptions)
        .values(&[name], false)
        .into_iter()
        .next()
        .map(|v| fold(&v));
    match first {
        Some(first) if first != key && exists(&first)? => Ok(Some(first)),
        _ => Ok(None),
    }
}

/// An Artist's page, or `None` if no Song (whose Tags are known) is theirs.
pub fn artist(library: &Library, name: &str) -> Result<Option<ArtistView>, LibraryError> {
    let Some(key) = artist_key(library, name)? else {
        return Ok(None);
    };
    let conn = library.conn();
    let name = conn
        .query_row("SELECT name FROM artist WHERE key = ?1", [&key], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
        .or_else(|| {
            // Only ever an Album Artist through compilations ("Various Artists").
            conn.query_row(
                "SELECT album_artist FROM album
                 WHERE key >= ?1 || char(31) AND key < ?1 || char(32) LIMIT 1",
                [&key],
                |r| r.get(0),
            )
            .ok()
        })
        .unwrap_or_else(|| name.to_owned());

    let songs = artist_song_ids(conn, &key)?;
    if songs.is_empty() {
        return Ok(None);
    }
    let album_keys: Vec<String> = conn
        .prepare_cached(&format!(
            "SELECT DISTINCT album_key FROM song
             WHERE album_key IS NOT NULL AND {KNOWN} AND {ARTIST_SONGS}"
        ))?
        .query_map([&key], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut tiles = album_tiles(conn, &album_keys)?;
    tiles.sort_by(|a, b| {
        (a.year.is_none(), a.year, a.name.to_lowercase(), &a.key).cmp(&(
            b.year.is_none(),
            b.year,
            b.name.to_lowercase(),
            &b.key,
        ))
    });
    let (albums, appears_on): (Vec<Tile>, Vec<Tile>) = tiles
        .into_iter()
        .partition(|t| t.album_artist.as_deref().map(fold).as_deref() == Some(&key));

    let loose_tracks = rows_where(
        conn,
        &format!(
            "song.album_key IS NULL AND {KNOWN}
             AND song.id IN (SELECT song_id FROM song_facet
                             WHERE facet IN ({ARTIST_FACETS}) AND value_key = ?1)
             ORDER BY song.title COLLATE NOCASE, song.rel_path"
        ),
        &key,
    )?;

    Ok(Some(ArtistView {
        name,
        key,
        songs: songs.len(),
        albums,
        appears_on,
        loose_tracks,
    }))
}

/// The ids of an Artist's Songs (as Artist or Album Artist, or on an Album of theirs).
fn artist_song_ids(conn: &Connection, key: &str) -> Result<HashSet<Vec<u8>>, LibraryError> {
    conn.prepare_cached(&format!(
        "SELECT id FROM song WHERE {KNOWN} AND {ARTIST_SONGS}"
    ))?
    .query_map([key], |r| r.get(0))?
    .collect::<Result<_, _>>()
    .map_err(Into::into)
}

/// An Artist's Songs in the order their page shows them: their Albums, then the
/// Albums they appear on (only their own Songs there), then Singles & Loose Tracks.
fn artist_songs(library: &Library, key: &str) -> Result<Vec<SongRow>, LibraryError> {
    let Some(view) = artist(library, key)? else {
        return Ok(Vec::new());
    };
    let conn = library.conn();
    let mine = artist_song_ids(conn, &view.key)?;
    let mut out = Vec::new();
    for album in view.albums.iter().chain(&view.appears_on) {
        out.extend(
            album_songs(conn, &album.key)?
                .into_iter()
                .filter(|s| mine.contains(s.id.0.as_bytes().as_slice())),
        );
    }
    out.extend(view.loose_tracks);
    Ok(out)
}

// ---------------------------------------------------------------------------------------
// Albums

/// An Album's page, by Album Artist and title as its jump-links name it.
pub fn album(
    library: &Library,
    album_artist: &str,
    title: &str,
) -> Result<Option<AlbumView>, LibraryError> {
    album_by_key(library, &album_key(album_artist, title))
}

/// An Album's page, by its key.
pub fn album_by_key(library: &Library, key: &str) -> Result<Option<AlbumView>, LibraryError> {
    let conn = library.conn();
    let Some(tile) = album_tiles(conn, &[key.to_owned()])?.pop() else {
        return Ok(None);
    };
    let is_compilation: bool = conn.query_row(
        "SELECT is_compilation FROM album WHERE key = ?1",
        [key],
        |r| r.get(0),
    )?;
    let songs = album_songs(conn, key)?;
    Ok(Some(AlbumView {
        key: tile.key,
        title: tile.name,
        album_artist: tile.album_artist.unwrap_or_default(),
        is_compilation,
        year: tile.year,
        duration_ms: songs.iter().filter_map(|s| s.duration_ms).sum(),
        cover: tile.cover,
        songs,
    }))
}

fn album_songs(conn: &Connection, key: &str) -> Result<Vec<SongRow>, LibraryError> {
    rows_where(
        conn,
        &format!(
            "song.album_key = ?1 AND {KNOWN}
             ORDER BY song.disc_no IS NULL, song.disc_no, song.track_no IS NULL,
                      song.track_no, song.title COLLATE NOCASE, song.rel_path"
        ),
        key,
    )
}

// ---------------------------------------------------------------------------------------
// Genres and Styles

/// A Genre's or Style's page, or `None` if it has no Song whose Tags are known.
pub fn tagged(
    library: &Library,
    kind: Tagged,
    name: &str,
) -> Result<Option<TaggedView>, LibraryError> {
    let conn = library.conn();
    let key = fold(name);
    let (table, has_songs) = grid_table(kind.grid());
    let shown: bool = conn.query_row(
        &format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE key = ?1 AND {has_songs})"),
        [&key],
        |r| r.get(0),
    )?;
    let tile = facet_tiles(
        conn,
        table,
        &format!("'{}'", kind.facet().as_str()),
        std::slice::from_ref(&key),
    )?
    .pop();
    let Some(tile) = tile.filter(|_| shown) else {
        return Ok(None);
    };
    let artist_keys: Vec<String> = conn
        .prepare_cached(
            "SELECT a.value_key FROM song_facet a
             WHERE a.facet = 'artist'
               AND a.song_id IN (SELECT song_id FROM song_facet WHERE facet = ?1 AND value_key = ?2)
             GROUP BY a.value_key ORDER BY count(DISTINCT a.song_id) DESC, a.value_key
             LIMIT ?3",
        )?
        .query_map(params![kind.facet().as_str(), key, n(TOP_ARTISTS)], |r| {
            r.get(0)
        })?
        .collect::<Result<_, _>>()?;
    Ok(Some(TaggedView {
        name: tile.name,
        key,
        songs: tile.songs,
        artists: facet_tiles(conn, "artist", ARTIST_FACETS, &artist_keys)?,
    }))
}

/// The order of a Genre's or Style's Songs: Album by Album, then those with no Album.
const TAGGED_ORDER: &str = "song.album_key IS NULL, song.album_key, song.disc_no IS NULL,
    song.disc_no, song.track_no IS NULL, song.track_no, song.title COLLATE NOCASE,
    song.rel_path, song.id";

/// `limit` Songs of a Genre or Style (by key) from `offset`.
pub fn tagged_songs(
    library: &Library,
    kind: Tagged,
    key: &str,
    offset: usize,
    limit: usize,
) -> Result<Vec<SongRow>, LibraryError> {
    let conn = library.conn();
    // Ids first, so the first-Artist lookup runs only for the page.
    let ids: Vec<Vec<u8>> = conn
        .prepare_cached(&format!(
            "SELECT song.id FROM song WHERE {KNOWN}
               AND song.id IN (SELECT song_id FROM song_facet WHERE facet = ?1 AND value_key = ?2)
             ORDER BY {TAGGED_ORDER} LIMIT ?3 OFFSET ?4"
        ))?
        .query_map(
            params![kind.facet().as_str(), key, n(limit), n(offset)],
            |r| r.get(0),
        )?
        .collect::<Result<_, _>>()?;
    rows_by_id(conn, &ids)
}

fn all_tagged_songs(
    library: &Library,
    kind: Tagged,
    key: &str,
) -> Result<Vec<SongRow>, LibraryError> {
    tagged_songs(library, kind, key, 0, usize::MAX)
}

// ---------------------------------------------------------------------------------------
// Songs

/// A Song's page: its details, and the Albums its Recording appears on. Any Song has
/// one, a cloud-only Song not read yet included.
pub fn song(library: &Library, id: SongId) -> Result<Option<SongView>, LibraryError> {
    let Some(details) = now_playing::song_details(library, id)? else {
        return Ok(None);
    };
    let conn = library.conn();
    let own: Option<String> = conn.query_row(
        "SELECT album_key FROM song WHERE id = ?1",
        [id.0.as_bytes()],
        |r| r.get(0),
    )?;
    let others = recordings::other_albums(library, id)?;
    let keys: Vec<String> = own
        .into_iter()
        .chain(others.into_iter().map(|a| a.key))
        .collect();
    let copies = recordings::recording_songs(library, id)?;
    let copies = rows_by_id(
        conn,
        &copies
            .iter()
            .map(|s| s.0.as_bytes().to_vec())
            .collect::<Vec<_>>(),
    )?;
    let versions = crate::versions::other_versions(library, id)?;
    let mut rows: HashMap<SongId, SongRow> = rows_by_id(
        conn,
        &versions
            .iter()
            .map(|v| v.song.0.as_bytes().to_vec())
            .collect::<Vec<_>>(),
    )?
    .into_iter()
    .map(|r| (r.id, r))
    .collect();
    let versions = versions
        .into_iter()
        .filter_map(|v| {
            Some(VersionRow {
                song: rows.remove(&v.song)?,
                label: v.label,
                album: v.album,
                linked: v.linked,
            })
        })
        .collect();
    Ok(Some(SongView {
        details,
        appears_on: album_tiles(conn, &keys)?,
        copies,
        versions,
    }))
}

// ---------------------------------------------------------------------------------------
// Entities by name

/// An Album, Artist, Genre or Style as links and search results name it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Entity {
    Album { artist: String, title: String },
    Artist { name: String },
    Genre { name: String },
    Style { name: String },
}

/// What a named entity plays, found the way its page is ([`album`], [`artist`],
/// [`tagged`]): its key, as a Queue source. `None` when it has no Song whose Tags are
/// known (a stale link).
pub fn resolve(library: &Library, entity: &Entity) -> Result<Option<QueueSource>, LibraryError> {
    let source = match entity {
        Entity::Album { artist, title } => QueueSource::Album {
            key: album_key(artist, title),
        },
        Entity::Artist { name } => match artist_key(library, name)? {
            Some(key) => QueueSource::Artist { key },
            None => return Ok(None),
        },
        Entity::Genre { name } => QueueSource::Genre { key: fold(name) },
        Entity::Style { name } => QueueSource::Style { key: fold(name) },
    };
    let Some((condition, key)) = songs_of(&source) else {
        return Ok(None);
    };
    let has_songs: bool = library.conn().query_row(
        &format!("SELECT EXISTS (SELECT 1 FROM song WHERE {condition})"),
        [key],
        |r| r.get(0),
    )?;
    Ok(has_songs.then_some(source))
}

/// The condition that picks an entity's Songs (whose Tags are known) from `song`, and
/// the key it takes as `?1`. `None` for sources that aren't an Album, Artist, Genre or
/// Style.
fn songs_of(source: &QueueSource) -> Option<(String, &str)> {
    let tagged = |facet: &str| {
        format!(
            "{KNOWN} AND song.id IN (SELECT song_id FROM song_facet
                                     WHERE facet = '{facet}' AND value_key = ?1)"
        )
    };
    match source {
        QueueSource::Album { key } => Some((format!("{KNOWN} AND song.album_key = ?1"), key)),
        QueueSource::Artist { key } => Some((format!("{KNOWN} AND {ARTIST_SONGS}"), key)),
        QueueSource::Genre { key } => Some((tagged("genre"), key)),
        QueueSource::Style { key } => Some((tagged("style"), key)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------
// Playing

/// The Songs to queue for **Play** or **Shuffle play** on an Album, Artist, Genre or
/// Style page, in the order the page shows them. `None` for other sources.
pub fn queue_songs(
    library: &Library,
    source: &QueueSource,
) -> Result<Option<Vec<QueueSong>>, LibraryError> {
    let rows = match source {
        QueueSource::Album { key } => album_songs(library.conn(), key)?,
        QueueSource::Artist { key } => artist_songs(library, key)?,
        QueueSource::Genre { key } => all_tagged_songs(library, Tagged::Genre, key)?,
        QueueSource::Style { key } => all_tagged_songs(library, Tagged::Style, key)?,
        _ => return Ok(None),
    };
    Ok(Some(
        rows.into_iter()
            .map(|s| QueueSong::new(s.id, s.artist.as_deref()))
            .collect(),
    ))
}

// ---------------------------------------------------------------------------------------
// Helpers

fn n(v: usize) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// Song rows matching a condition on `song` (which may end with an ORDER BY) with one
/// parameter.
fn rows_where(
    conn: &Connection,
    condition: &str,
    param: &str,
) -> Result<Vec<SongRow>, LibraryError> {
    conn.prepare_cached(&format!("SELECT {ROW_COLUMNS} FROM song WHERE {condition}"))?
        .query_map([param], row)?
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}

/// Song rows in the order of `ids`.
fn rows_by_id(conn: &Connection, ids: &[Vec<u8>]) -> Result<Vec<SongRow>, LibraryError> {
    let mut found: HashMap<Vec<u8>, SongRow> = HashMap::with_capacity(ids.len());
    for chunk in ids.chunks(500) {
        let marks = vec!["?"; chunk.len()].join(", ");
        let mut stmt = conn.prepare(&format!(
            "SELECT {ROW_COLUMNS} FROM song WHERE song.id IN ({marks})"
        ))?;
        for r in stmt.query_map(params_from_iter(chunk), row)? {
            let r = r?;
            found.insert(r.id.0.as_bytes().to_vec(), r);
        }
    }
    Ok(ids.iter().filter_map(|id| found.remove(id)).collect())
}

#[cfg(test)]
mod tests;
