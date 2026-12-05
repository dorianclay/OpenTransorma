//! Artists and Albums whose names match a query, for the grouped results of the
//! Search UI (docs/spec/search.md, "Artists and Albums").
//!
//! An Artist matches when every word of the query starts a word of its name, and an
//! Album when every word starts a word of its title or its Album Artist, compared as
//! [`search_text`](super::search_text), the same as Songs. Artists are read from the
//! derived `artist` table in full (one row per Artist, a fraction of the Songs).
//! There can be as many Albums as Songs, so Albums are looked for among the Albums of
//! Songs whose Album or Artists match in `song_search`, then checked the same way.

use rusqlite::{Connection, params};
use serde::Serialize;

use super::{is_apostrophe, is_word_char, query_terms};
use crate::library::{Library, LibraryError};

/// What matched, best first, and whether more did than were asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Matches<T> {
    pub items: Vec<T>,
    pub more: bool,
}

impl<T> Default for Matches<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            more: false,
        }
    }
}

/// An Artist, named the way its page is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistMatch {
    pub name: String,
}

/// An Album, named the way its page is: by title and Album Artist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumMatch {
    pub title: String,
    pub album_artist: String,
}

/// Up to `limit` Artists whose names match `query`. Best first: names that start with
/// the query, then shorter names, then by name.
pub fn artists(
    library: &Library,
    query: &str,
    limit: usize,
) -> Result<Matches<ArtistMatch>, LibraryError> {
    Ok(artists_in(library.conn(), query, limit)?)
}

/// Up to `limit` Albums whose title or Album Artist match `query`. Best first: titles
/// that start with the query, then titles matching every word on their own, then
/// Albums that needed their Album Artist; within each, shorter titles, then by title.
pub fn albums(
    library: &Library,
    query: &str,
    limit: usize,
) -> Result<Matches<AlbumMatch>, LibraryError> {
    Ok(albums_in(library.conn(), query, limit)?)
}

fn artists_in(
    conn: &Connection,
    query: &str,
    limit: usize,
) -> rusqlite::Result<Matches<ArtistMatch>> {
    let terms = query_terms(query);
    if terms.is_empty() || limit == 0 {
        return Ok(Matches::default());
    }
    let phrase = terms.join(" ");
    // (rank, length, key, name)
    let mut found: Vec<(u8, usize, String, String)> = Vec::new();
    let mut stmt = conn.prepare_cached("SELECT key, name FROM artist")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let key = row.get_ref(0)?.as_str()?;
        let words = words_of_key(key);
        if !all_start_words(&terms, &words) {
            continue;
        }
        let rank = u8::from(!words.join(" ").starts_with(&phrase));
        found.push((
            rank,
            words.iter().map(|w| w.len()).sum(),
            key.to_owned(),
            row.get(1)?,
        ));
    }
    Ok(best(found, limit, |(_, _, _, name)| ArtistMatch { name }))
}

/// How many matching Songs are looked through for Albums at most. Like
/// [`super::RANKED_AT_MOST`], this only affects one- or two-letter queries in a large
/// Library: past this many, only the first ones in index order are looked at.
const ALBUM_SONGS_AT_MOST: i64 = 2_000;

fn albums_in(
    conn: &Connection,
    query: &str,
    limit: usize,
) -> rusqlite::Result<Matches<AlbumMatch>> {
    let terms = query_terms(query);
    if terms.is_empty() || limit == 0 {
        return Ok(Matches::default());
    }
    let phrase = terms.join(" ");
    // (rank, length, key, (title, album artist))
    let mut found: Vec<(u8, usize, String, (String, String))> = Vec::new();
    // Candidates: the Albums of Songs whose Album or Artists columns match. There can
    // be as many Albums as Songs, too many to read on every keystroke.
    let quoted: Vec<String> = terms.iter().map(|t| format!("\"{t}\"*")).collect();
    let expression = format!("{{album artists}} : ({})", quoted.join(" "));
    let mut stmt = conn.prepare_cached(
        "SELECT key, title, album_artist FROM album WHERE key IN (
             SELECT s.album_key FROM (
                 SELECT rowid AS doc FROM song_search WHERE song_search MATCH ?1 LIMIT ?2
             ) AS m
             JOIN search_doc AS d ON d.doc = m.doc
             JOIN song AS s ON s.id = d.song_id
             WHERE s.album_key IS NOT NULL
         )",
    )?;
    let mut rows = stmt.query(params![expression, ALBUM_SONGS_AT_MOST])?;
    while let Some(row) = rows.next()? {
        let key = row.get_ref(0)?.as_str()?;
        // The key is the folded Album Artist and the folded title (facets::album_key).
        let (artist_key, title_key) = key.split_once('\u{1f}').unwrap_or(("", key));
        let title = words_of_key(title_key);
        let rank = if all_start_words(&terms, &title) {
            u8::from(!title.join(" ").starts_with(&phrase))
        } else {
            let mut both = title.clone();
            both.extend(words_of_key(artist_key));
            if !all_start_words(&terms, &both) {
                continue;
            }
            2
        };
        let length = title.iter().map(|w| w.len()).sum();
        found.push((rank, length, key.to_owned(), (row.get(1)?, row.get(2)?)));
    }
    Ok(best(found, limit, |(_, _, _, (title, album_artist))| {
        AlbumMatch {
            title,
            album_artist,
        }
    }))
}

/// The words of a folded key, as the search index would hold them: apostrophes
/// removed, split where the tokenizer splits.
fn words_of_key(key: &str) -> Vec<String> {
    let text: String = key.chars().filter(|&c| !is_apostrophe(c)).collect();
    text.split(|c: char| !is_word_char(c))
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether every term starts some word.
fn all_start_words(terms: &[String], words: &[String]) -> bool {
    terms
        .iter()
        .all(|t| words.iter().any(|w| w.starts_with(t.as_str())))
}

fn best<K: Ord, T, U>(
    mut found: Vec<(u8, usize, K, T)>,
    limit: usize,
    f: impl Fn((u8, usize, K, T)) -> U,
) -> Matches<U> {
    found.sort_unstable_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    let more = found.len() > limit;
    found.truncate(limit);
    Matches {
        items: found.into_iter().map(f).collect(),
        more,
    }
}
