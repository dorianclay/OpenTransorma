//! Searching the Library (docs/spec/search.md).
//!
//! One SQLite FTS5 index, `song_search`, holds one document per Song: its title,
//! Artists (Artist and Album Artist Facet values), Album title, Genres and Styles, each
//! [`search_text`]-folded. File paths are not indexed; the Files view filters paths
//! itself. The index is derived: [`crate::facets`] keeps it up to date whenever it
//! re-derives Songs, a deleted Song leaves it through a trigger, and it can be rebuilt
//! from `song` and `song_facet` at any time.
//!
//! A query is folded the same way and every word becomes a prefix term, all of which
//! must match (`kar mon` finds "Karimo Monday"). Results are ranked by bm25 with column
//! weights title > Artists > Album > Genres = Styles. When nothing matches, a "did you
//! mean" suggestion is looked for in the index's own vocabulary ([`suggest`]).

mod groups;
mod index;
mod suggest;

use rusqlite::{Connection, params};
use serde::Serialize;
use uuid::Uuid;

use crate::fold::fold;
use crate::library::{Library, LibraryError};
use crate::queue::SongId;

pub use groups::{AlbumMatch, ArtistMatch, Matches, albums, artists};
pub(crate) use index::{index_songs, rebuild};

/// What a search found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResults {
    /// Best match first.
    pub songs: Vec<SongId>,
    /// More Songs match than were asked for.
    pub more: bool,
    /// When nothing matched: a respelt query that would find something, with each
    /// respelt word as the Library spells it (e.g. `Journée` for `jornee`).
    pub suggestion: Option<String>,
}

/// Finds up to `limit` Songs matching `query`, best first.
pub fn search(library: &Library, query: &str, limit: usize) -> Result<SearchResults, LibraryError> {
    Ok(search_in(library.conn(), query, limit)?)
}

/// Builds the whole index again from `song` and `song_facet`. Only needed to repair it:
/// it is kept up to date as Songs change.
pub fn rebuild_index(library: &Library) -> Result<(), LibraryError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    rebuild(&tx)?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn search_in(
    conn: &Connection,
    query: &str,
    limit: usize,
) -> rusqlite::Result<SearchResults> {
    let Some(expression) = match_expression(query) else {
        return Ok(SearchResults::default());
    };
    let (songs, more) = matching_songs(conn, &expression, limit)?;
    let suggestion = if songs.is_empty() && limit > 0 {
        suggest::suggest(conn, query)?
    } else {
        None
    };
    Ok(SearchResults {
        songs,
        more,
        suggestion,
    })
}

/// The text the index holds for `text`, and the text a query is matched as: [`fold`]
/// (so `2LØT` is `2lot` and `Journée` is `journee`), then apostrophes removed, so
/// `dont` finds "Don't" (the tokenizer would otherwise split it into `don` and `t`).
pub fn search_text(text: &str) -> String {
    let mut folded = fold(text);
    folded.retain(|c| !is_apostrophe(c));
    folded
}

fn is_apostrophe(c: char) -> bool {
    matches!(
        c,
        '\'' | '\u{2018}' | '\u{2019}' | '\u{02bc}' | '`' | '\u{00b4}'
    )
}

/// Whether the tokenizer (`unicode61`) keeps `c` inside a word. It keeps letters,
/// numbers and private-use characters, and splits on everything else.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '\u{e000}'..='\u{f8ff}')
}

/// The query's words, folded, as the tokenizer splits them.
fn query_terms(query: &str) -> Vec<String> {
    search_text(query)
        .split(|c: char| !is_word_char(c))
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The FTS5 query for what the user typed: each word a quoted prefix term, all of
/// which must match. Quoting means FTS5 syntax (`AND`, `-`, `"`, `:`…) is just text.
/// `None` if the query has no words.
fn match_expression(query: &str) -> Option<String> {
    let terms = query_terms(query);
    if terms.is_empty() {
        return None;
    }
    let quoted: Vec<String> = terms.iter().map(|t| format!("\"{t}\"*")).collect();
    Some(quoted.join(" "))
}

/// How many matching Songs are ranked at most. Ranking costs about a microsecond a
/// Song, so a one-letter query matching most of a 100k-Song Library would blow the
/// keystroke budget. Past this many, only the first this many (in index order) are
/// ranked; every letter typed narrows the matches, so this only affects very short,
/// very common queries.
pub const RANKED_AT_MOST: usize = 10_000;

/// Up to `limit` Songs matching an FTS5 expression, best first, and whether there are
/// more.
fn matching_songs(
    conn: &Connection,
    expression: &str,
    limit: usize,
) -> rusqlite::Result<(Vec<SongId>, bool)> {
    if limit == 0 {
        return Ok((Vec::new(), false));
    }
    let mut stmt = conn.prepare_cached(
        // The innermost query reads `rank` (bm25) for at most ?3 rows; the next sorts
        // them. Neither can be flattened into its outer query, as both have a LIMIT.
        "SELECT d.song_id FROM (
             SELECT doc, score FROM (
                 SELECT rowid AS doc, rank AS score FROM song_search
                 WHERE song_search MATCH ?1 LIMIT ?3
             ) ORDER BY score, doc LIMIT ?2
         ) AS m JOIN search_doc AS d ON d.doc = m.doc
         ORDER BY m.score, m.doc",
    )?;
    let fetch = i64::try_from(limit).unwrap_or(i64::MAX - 1) + 1;
    let ranked = i64::try_from(RANKED_AT_MOST.max(limit)).unwrap_or(i64::MAX - 1) + 1;
    let mut songs = Vec::with_capacity(limit.min(1024));
    let mut more = false;
    let rows = stmt.query_map(params![expression, fetch, ranked], |r| {
        r.get::<_, Vec<u8>>(0)
    })?;
    for id in rows {
        let id = id?;
        if songs.len() == limit {
            more = true;
            break;
        }
        if let Ok(uuid) = Uuid::from_slice(&id) {
            songs.push(SongId(uuid));
        }
    }
    Ok((songs, more))
}

#[cfg(test)]
mod tests;
