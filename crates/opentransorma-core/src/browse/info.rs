//! **Info** on an Album, Artist, Genre or Style (docs/spec/browse.md, "Right-click
//! menus"): what the Library Database knows about its Songs, summed up. Never opens a
//! file, so it costs nothing on cloud-only Songs.

use std::collections::{BTreeSet, HashMap};

use rusqlite::{Connection, params};
use serde::Serialize;

use super::songs_of;
use crate::library::{Library, LibraryError};
use crate::queue::QueueSource;

/// How many Genres or Styles are named; the rest are only counted.
const NAMED: usize = 12;

/// What **Info** shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityInfo {
    pub songs: usize,
    /// The Songs' lengths added up; a Song whose length isn't known counts as none.
    pub duration_ms: i64,
    /// The earliest and latest years its Songs are tagged with.
    pub first_year: Option<i64>,
    pub last_year: Option<i64>,
    /// Those of its Songs, the most used first.
    pub genres: Names,
    pub styles: Names,
    /// Plays in Listening History.
    pub plays: usize,
    pub last_played_at: Option<i64>,
    /// When its first and its newest Song were first found.
    pub first_added_at: i64,
    pub last_added_at: i64,
    /// The most used first.
    pub formats: Vec<FormatCount>,
    /// Albums only: the folder its files are in (`""` for the Root Folder), or the
    /// folders when they share none.
    pub folders: Vec<String>,
}

/// The first few names of a list, and how many more there are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Names {
    pub names: Vec<String>,
    pub more: usize,
}

/// A file format, and how many Songs have it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatCount {
    pub name: String,
    pub songs: usize,
}

/// **Info** on an Album, Artist, Genre or Style, by its key. `None` for other sources,
/// or when it has no Song whose Tags are known.
pub fn info(library: &Library, source: &QueueSource) -> Result<Option<EntityInfo>, LibraryError> {
    let Some((condition, key)) = songs_of(source) else {
        return Ok(None);
    };
    let conn = library.conn();
    let mut songs = 0;
    let mut duration_ms = 0;
    let mut years: Option<(i64, i64)> = None;
    let mut added: Option<(i64, i64)> = None;
    let mut formats: HashMap<String, usize> = HashMap::new();
    let mut present = BTreeSet::new();
    let mut missing = BTreeSet::new();
    let is_album = matches!(source, QueueSource::Album { .. });

    let mut stmt = conn.prepare_cached(&format!(
        "SELECT duration_ms, year, first_seen_at, codec, rel_path, status
         FROM song WHERE {condition}"
    ))?;
    let mut rows = stmt.query([key])?;
    while let Some(r) = rows.next()? {
        songs += 1;
        duration_ms += r.get::<_, Option<i64>>(0)?.unwrap_or(0);
        if let Some(year) = r.get::<_, Option<i64>>(1)?.filter(|y| *y > 0) {
            years = Some(widen(years, year));
        }
        added = Some(widen(added, r.get(2)?));
        let codec = r.get_ref(3)?.as_str_or_null().ok().flatten();
        let path = r.get_ref(4)?.as_str().unwrap_or_default();
        *formats.entry(format_name(codec, path)).or_default() += 1;
        if is_album {
            let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
            let gone = r.get_ref(5)?.as_str().is_ok_and(|s| s == "missing");
            let folders = if gone { &mut missing } else { &mut present };
            if !folders.contains(folder) {
                folders.insert(folder.to_owned());
            }
        }
    }
    let Some((first_added_at, last_added_at)) = added else {
        return Ok(None);
    };

    let (plays, last_played_at) = conn
        .prepare_cached(&format!(
            "SELECT count(*), max(started_at) FROM play
             WHERE song_id IN (SELECT id FROM song WHERE {condition})"
        ))?
        .query_row([key], |r| Ok((r.get::<_, i64>(0)? as usize, r.get(1)?)))?;

    let mut formats: Vec<FormatCount> = formats
        .into_iter()
        .map(|(name, songs)| FormatCount { name, songs })
        .collect();
    formats.sort_by(|a, b| b.songs.cmp(&a.songs).then_with(|| a.name.cmp(&b.name)));

    Ok(Some(EntityInfo {
        songs,
        duration_ms,
        first_year: years.map(|y| y.0),
        last_year: years.map(|y| y.1),
        genres: facet_names(conn, "genre", &condition, key)?,
        styles: facet_names(conn, "style", &condition, key)?,
        plays,
        last_played_at,
        first_added_at,
        last_added_at,
        formats,
        // Where a Missing Song's file used to be only counts when all are Missing.
        folders: shared_folder(if present.is_empty() { missing } else { present }),
    }))
}

fn widen(range: Option<(i64, i64)>, value: i64) -> (i64, i64) {
    range.map_or((value, value), |(low, high)| {
        (low.min(value), high.max(value))
    })
}

/// The Genres or Styles (`facet`, also the name of its table) of the Songs `condition`
/// picks, the most used first.
fn facet_names(
    conn: &Connection,
    facet: &str,
    condition: &str,
    key: &str,
) -> Result<Names, LibraryError> {
    let mut names: Vec<String> = conn
        .prepare_cached(&format!(
            "SELECT coalesce((SELECT name FROM {facet} WHERE {facet}.key = f.value_key),
                             min(f.value))
             FROM song_facet f
             WHERE f.facet = ?2 AND f.song_id IN (SELECT id FROM song WHERE {condition})
             GROUP BY f.value_key ORDER BY count(*) DESC, f.value_key"
        ))?
        .query_map(params![key, facet], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let more = names.len().saturating_sub(NAMED);
    names.truncate(NAMED);
    Ok(Names { names, more })
}

/// A Song's file format in the words people use: its codec, but the file type for
/// uncompressed audio (WAV, AIFF) and for a file whose codec isn't known.
fn format_name(codec: Option<&str>, rel_path: &str) -> String {
    match codec {
        Some(codec) if codec != "PCM" && codec != "unknown" => codec.to_owned(),
        _ => {
            let name = rel_path.rsplit('/').next().unwrap_or_default();
            match name.rsplit_once('.').map(|(_, ext)| ext.to_uppercase()) {
                Some(ext) if ext == "AIF" || ext == "AIFC" => "AIFF".into(),
                Some(ext) if ext == "WAVE" => "WAV".into(),
                Some(ext) => ext,
                None => "Unknown".into(),
            }
        }
    }
}

/// The deepest folder holding all of `folders` ("CD1" and "CD2" are in their Album's
/// folder), or all of them when only the Root Folder does.
fn shared_folder(folders: BTreeSet<String>) -> Vec<String> {
    let mut each = folders.iter();
    let Some(first) = each.next() else {
        return Vec::new();
    };
    let mut shared: Vec<&str> = first.split('/').collect();
    for folder in each {
        let same = shared
            .iter()
            .zip(folder.split('/'))
            .take_while(|(a, b)| *a == b)
            .count();
        shared.truncate(same);
    }
    let shared = shared.join("/");
    if shared.is_empty() {
        folders.into_iter().collect()
    } else {
        vec![shared]
    }
}
