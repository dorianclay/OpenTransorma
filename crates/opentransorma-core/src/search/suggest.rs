//! "Did you mean": when a search finds nothing, respell the words the index has never
//! seen, using the index's own vocabulary (`song_search_vocab`).
//!
//! A word needs respelling when no indexed term starts with it. Its replacement is the
//! term with the smallest edit distance (insertions, deletions, substitutions and
//! swaps of neighbours) between the word and the start of the term, so a word still
//! being typed (`jorn`) is matched against `journee` as well as a finished one
//! (`jornee`). Words under 3 letters are never respelt; up to 5 letters may be 1 edit
//! away, longer ones 2. Ties go to the term in the most Songs, then the shortest.
//! Only terms starting with the word's first letter, its first two letters swapped, or
//! its second and third letters are looked at, which keeps this to a small slice of
//! the vocabulary: a misspelt first letter, or a missing one, isn't corrected (a
//! swapped or extra one is).
//! The respelt query is offered only if it finds something.
//!
//! The index holds folded text, so a respelt word is shown the way the Library spells
//! it ([`library_spelling`]): `jornee` suggests "Journée", not `journee`. Words that
//! needed no respelling are shown as they were typed.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};
use unicode_normalization::char::is_combining_mark;

use super::{is_apostrophe, is_word_char, match_expression, matching_songs, query_terms};

/// A respelt query that finds something, in the Library's spelling (see the module
/// docs), words joined by spaces.
pub(super) fn suggest(conn: &Connection, query: &str) -> rusqlite::Result<Option<String>> {
    // (as shown, as searched, respelt)
    let mut respelt: Vec<(String, String, bool)> = Vec::new();
    for (typed, term) in typed_words(query) {
        if is_known_prefix(conn, &term)? {
            respelt.push((typed, term, false));
            continue;
        }
        match closest_term(conn, &term)? {
            Some(better) => respelt.push((String::new(), better, true)),
            None => return Ok(None),
        }
    }
    if !respelt.iter().any(|(_, _, changed)| *changed) {
        return Ok(None);
    }
    let searched: Vec<&str> = respelt.iter().map(|(_, term, _)| term.as_str()).collect();
    let finds_something = match match_expression(&searched.join(" ")) {
        Some(expression) => !matching_songs(conn, &expression, 1)?.0.is_empty(),
        None => false,
    };
    if !finds_something {
        return Ok(None);
    }
    let mut shown = Vec::with_capacity(respelt.len());
    for (typed, term, changed) in respelt {
        shown.push(if changed {
            library_spelling(conn, &term)?.unwrap_or(term)
        } else {
            typed
        });
    }
    Ok(Some(shown.join(" ")))
}

/// The words of `text` as written, each with the one search term it folds to. The
/// words are split where the tokenizer would split the folded text, so `AC/DC` is
/// `AC` and `DC`; apostrophes and combining marks stay inside a word, as folding
/// removes them (`Don’t` is one word, `dont`). A word that folds to several terms
/// (rare: `½` folds to `1⁄2`) gives each term as itself.
fn typed_words(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for word in written_words(text) {
        let mut terms = query_terms(word);
        if terms.len() == 1 {
            out.push((word.to_owned(), terms.pop().unwrap_or_default()));
        } else {
            out.extend(terms.into_iter().map(|t| (t.clone(), t)));
        }
    }
    out
}

/// The words of `text` as written (see [`typed_words`]), without apostrophes at
/// either end, so a quoted 'Journée' is `Journée`.
fn written_words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(is_word_char(c) || is_apostrophe(c) || is_combining_mark(c)))
        .map(|w| w.trim_matches(is_apostrophe))
        .filter(|w| !w.is_empty())
}

/// How many Songs containing a word are read to find how the Library spells it.
const SPELLINGS_FROM: i64 = 50;

/// How the Library spells the indexed term `term`: the most common spelling of it
/// among the titles, Albums, Artists, Genres and Styles of up to [`SPELLINGS_FROM`]
/// Songs containing it (ties: the smallest, so "Journée" beats "journée"). `None` if
/// none of them spells it as a word of its own.
fn library_spelling(conn: &Connection, term: &str) -> rusqlite::Result<Option<String>> {
    // A vocabulary term is all word characters, so quoting it is enough; without `*`
    // it matches the whole word only.
    let ids: Vec<Vec<u8>> = conn
        .prepare_cached(
            "SELECT d.song_id FROM (
                 SELECT rowid AS doc FROM song_search WHERE song_search MATCH ?1 LIMIT ?2
             ) AS m JOIN search_doc AS d ON d.doc = m.doc",
        )?
        .query_map(params![format!("\"{term}\""), SPELLINGS_FROM], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut song = conn.prepare_cached("SELECT title, album FROM song WHERE id = ?1")?;
    let mut facets = conn.prepare_cached(
        "SELECT value FROM song_facet
         WHERE song_id = ?1 AND facet IN ('artist', 'album_artist', 'genre', 'style')",
    )?;
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut count = |value: &str| {
        for (word, folded) in typed_words(value) {
            if folded == term {
                *counts.entry(word).or_default() += 1;
            }
        }
    };
    for id in &ids {
        let (title, album) = song.query_row([id], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(1)?,
            ))
        })?;
        title.iter().chain(&album).for_each(|v| count(v));
        let mut rows = facets.query([id])?;
        while let Some(row) = rows.next()? {
            count(row.get_ref(0)?.as_str()?);
        }
    }
    Ok(counts
        .into_iter()
        .min_by(|(a, m), (b, n)| n.cmp(m).then_with(|| a.cmp(b)))
        .map(|(word, _)| word))
}

/// Whether some indexed term starts with `term`.
fn is_known_prefix(conn: &Connection, term: &str) -> rusqlite::Result<bool> {
    // Every term starting with `term` sorts between it and it followed by the last
    // code point.
    let end = format!("{term}\u{10ffff}");
    Ok(conn
        .prepare_cached("SELECT 1 FROM song_search_vocab WHERE term >= ?1 AND term < ?2 LIMIT 1")?
        .query_row([term, end.as_str()], |_| Ok(()))
        .optional()?
        .is_some())
}

/// How many edits a word of this many letters may be from its replacement.
fn max_edits(letters: usize) -> usize {
    match letters {
        0..=2 => 0,
        3..=5 => 1,
        _ => 2,
    }
}

/// The indexed term closest to `term` (see the module docs), if any is close enough.
fn closest_term(conn: &Connection, term: &str) -> rusqlite::Result<Option<String>> {
    let word: Vec<char> = term.chars().collect();
    let max = max_edits(word.len());
    if max == 0 {
        return Ok(None);
    }
    let mut stmt = conn
        .prepare_cached("SELECT term, doc FROM song_search_vocab WHERE term >= ?1 AND term < ?2")?;
    // (edits, -songs, length, term): the smallest is best.
    let mut best: Option<(usize, i64, usize, String)> = None;
    let mut candidate = Vec::new();
    // Terms starting with the same letter; with the first two letters swapped; and
    // without an extra first letter. (`max > 0`, so the word has at least 3 letters.)
    let mut starts: Vec<String> = vec![word[0].to_string()];
    for other in [[word[1], word[0]], [word[1], word[2]]] {
        let other: String = other.iter().collect();
        // Already covered by the first letter's range, or listed.
        if !other.starts_with(word[0]) && !starts.contains(&other) {
            starts.push(other);
        }
    }
    for start in starts {
        let end = format!("{start}\u{10ffff}");
        let mut rows = stmt.query([start.as_str(), end.as_str()])?;
        while let Some(row) = rows.next()? {
            let text = row.get_ref(0)?.as_str()?;
            candidate.clear();
            candidate.extend(text.chars());
            let limit = best.as_ref().map_or(max, |b| b.0);
            let Some(edits) = prefix_distance(&word, &candidate, limit) else {
                continue;
            };
            let songs: i64 = row.get(1)?;
            let key = (edits, -songs, candidate.len(), text.to_owned());
            if best.as_ref().is_none_or(|b| key < *b) {
                best = Some(key);
            }
        }
    }
    Ok(best.map(|b| b.3))
}

/// The edit distance (optimal string alignment) from `word` to the closest prefix of
/// `term`, if it is at most `max`.
fn prefix_distance(word: &[char], term: &[char], max: usize) -> Option<usize> {
    if term.len() + max < word.len() {
        return None;
    }
    // Three rows of the usual table: rows are `word`'s letters, columns `term`'s.
    let width = term.len() + 1;
    let mut before: Vec<usize> = vec![0; width];
    let mut previous: Vec<usize> = (0..width).collect();
    let mut current: Vec<usize> = vec![0; width];
    for i in 1..=word.len() {
        current[0] = i;
        let mut row_min = current[0];
        for j in 1..width {
            let cost = usize::from(word[i - 1] != term[j - 1]);
            let mut d = (previous[j] + 1)
                .min(current[j - 1] + 1)
                .min(previous[j - 1] + cost);
            if i > 1 && j > 1 && word[i - 1] == term[j - 2] && word[i - 2] == term[j - 1] {
                d = d.min(before[j - 2] + 1);
            }
            current[j] = d;
            row_min = row_min.min(d);
        }
        if row_min > max {
            return None;
        }
        std::mem::swap(&mut before, &mut previous);
        std::mem::swap(&mut previous, &mut current);
    }
    // `previous` is now the last row: the distance to each prefix of `term`.
    previous.iter().copied().min().filter(|&d| d <= max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn distance(word: &str, term: &str) -> Option<usize> {
        let w: Vec<char> = word.chars().collect();
        let t: Vec<char> = term.chars().collect();
        prefix_distance(&w, &t, 2)
    }

    #[test]
    fn distance_is_to_the_closest_start_of_the_term() {
        assert_eq!(distance("journee", "journee"), Some(0));
        assert_eq!(distance("jour", "journee"), Some(0));
        assert_eq!(distance("jornee", "journee"), Some(1));
        assert_eq!(distance("jorn", "journee"), Some(1));
        assert_eq!(
            distance("juornee", "journee"),
            Some(1),
            "a swap is one edit"
        );
        assert_eq!(distance("beyonse", "beyonce"), Some(1));
        assert_eq!(distance("xyzzy", "journee"), None);
        assert_eq!(distance("journeeee", "journee"), Some(2));
    }

    #[test]
    fn short_words_may_be_fewer_edits_away() {
        assert_eq!(max_edits(2), 0);
        assert_eq!(max_edits(4), 1);
        assert_eq!(max_edits(6), 2);
    }
}
