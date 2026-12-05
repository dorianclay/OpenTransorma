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

use rusqlite::{Connection, OptionalExtension};

use super::{match_expression, matching_songs, query_terms};

/// A respelt query that finds something, as folded words joined by spaces.
pub(super) fn suggest(conn: &Connection, query: &str) -> rusqlite::Result<Option<String>> {
    let terms = query_terms(query);
    let mut respelt = Vec::with_capacity(terms.len());
    let mut changed = false;
    for term in terms {
        if is_known_prefix(conn, &term)? {
            respelt.push(term);
            continue;
        }
        match closest_term(conn, &term)? {
            Some(better) => {
                respelt.push(better);
                changed = true;
            }
            None => return Ok(None),
        }
    }
    if !changed {
        return Ok(None);
    }
    let suggestion = respelt.join(" ");
    let finds_something = match match_expression(&suggestion) {
        Some(expression) => !matching_songs(conn, &expression, 1)?.0.is_empty(),
        None => false,
    };
    Ok(finds_something.then_some(suggestion))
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
