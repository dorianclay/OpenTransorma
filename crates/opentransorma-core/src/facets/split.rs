//! Splitting one Tag field's values into Facet values (pure; no database).

use std::collections::HashSet;

use crate::fold::{Folder, fold};

/// Splits a field's values on Separators, keeping Split Exceptions whole.
///
/// ```
/// use opentransorma_core::facets::Splitter;
///
/// let artists = Splitter::new(&[", ", ", & "], &["Tyler, The Creator"]);
/// assert_eq!(
///     artists.values(&["KETTAMA, Shady Nasty, & Fred again.."], false),
///     ["KETTAMA", "Shady Nasty", "Fred again.."]
/// );
/// assert_eq!(
///     artists.values(&["Tyler, The Creator, Kali Uchis"], false),
///     ["Tyler, The Creator", "Kali Uchis"]
/// );
/// ```
#[derive(Debug, Clone)]
pub struct Splitter {
    /// Longest first, so `, & ` wins over `, `.
    separators: Vec<String>,
    /// Folded, longest first.
    exceptions: Vec<String>,
}

impl Splitter {
    /// Empty Separators and Split Exceptions are ignored.
    pub fn new(separators: &[impl AsRef<str>], exceptions: &[impl AsRef<str>]) -> Self {
        let mut separators: Vec<String> = separators
            .iter()
            .map(|s| s.as_ref().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        separators.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        separators.dedup();
        let mut exceptions: Vec<String> = exceptions
            .iter()
            .map(|e| fold(e.as_ref()))
            .filter(|e| !e.is_empty())
            .collect();
        exceptions.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        exceptions.dedup();
        Self {
            separators,
            exceptions,
        }
    }

    /// The Facet values of one field, given its values in Tag order.
    ///
    /// - Values the file holds natively as several values (`native_multi`) are never
    ///   split; otherwise each value is split on the Separators.
    /// - A Split Exception (compared folded) is kept whole wherever it is a whole
    ///   piece of the value.
    /// - Pieces are trimmed, empty pieces dropped, and the first spelling of each folded
    ///   value kept, in order.
    pub fn values(&self, values: &[&str], native_multi: bool) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for value in values {
            let pieces = if native_multi {
                vec![value.trim()]
            } else {
                self.split(value)
            };
            for piece in pieces {
                if !piece.is_empty() && seen.insert(fold(piece)) {
                    out.push(piece.to_owned());
                }
            }
        }
        out
    }

    /// Splits one value into trimmed pieces (empty pieces dropped, duplicates kept).
    pub fn split<'v>(&self, value: &'v str) -> Vec<&'v str> {
        let mut pieces = Vec::new();
        let mut start = 0;
        let mut i = 0;
        let mut at_piece_start = true;
        while i < value.len() {
            if at_piece_start {
                at_piece_start = false;
                let k = i + (value[i..].len() - value[i..].trim_start().len());
                if let Some(end) = self.exception_at(value, k) {
                    i = end;
                    continue;
                }
            }
            if let Some(sep) = self.separator_at(value, i) {
                pieces.push(value[start..i].trim());
                i += sep.len();
                start = i;
                at_piece_start = true;
                continue;
            }
            i += value[i..].chars().next().map_or(1, char::len_utf8);
        }
        pieces.push(value[start..].trim());
        pieces.retain(|p| !p.is_empty());
        pieces
    }

    fn separator_at(&self, value: &str, i: usize) -> Option<&str> {
        self.separators
            .iter()
            .find(|s| value[i..].starts_with(s.as_str()))
            .map(String::as_str)
    }

    /// Where a Split Exception starting at `i` ends, if one does and it is followed by
    /// a Separator or the end of the value.
    fn exception_at(&self, value: &str, i: usize) -> Option<usize> {
        self.exceptions.iter().find_map(|exception| {
            let end = folded_prefix(&value[i..], exception)? + i;
            let rest = &value[end..];
            (rest.trim().is_empty() || self.separator_at(value, end).is_some()).then_some(end)
        })
    }
}

/// The length of the shortest prefix of `text` that folds to `folded`, if any.
fn folded_prefix(text: &str, folded: &str) -> Option<usize> {
    let mut folder = Folder::default();
    for (i, c) in text.char_indices() {
        folder.push(c);
        let so_far = folder.as_str();
        if so_far.len() >= folded.len() {
            return (so_far == folded).then_some(i + c.len_utf8());
        }
        if !folded.starts_with(so_far) {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: &[&str] = &[];

    fn artists(exceptions: &[&str]) -> Splitter {
        Splitter::new(&[", ", ", & ", " & "], exceptions)
    }

    #[test]
    fn the_longest_separator_wins() {
        assert_eq!(
            Splitter::new(&[", ", ", & "], NONE)
                .values(&["KETTAMA, Shady Nasty, & Fred again.."], false),
            ["KETTAMA", "Shady Nasty", "Fred again.."]
        );
        // Same result whatever order the Separators are given in.
        assert_eq!(
            Splitter::new(&[", & ", ", "], NONE)
                .values(&["KETTAMA, Shady Nasty, & Fred again.."], false),
            ["KETTAMA", "Shady Nasty", "Fred again.."]
        );
    }

    #[test]
    fn split_exceptions_stay_whole() {
        assert_eq!(
            artists(NONE).values(&["Tyler, The Creator"], false),
            ["Tyler", "The Creator"]
        );
        let excepted = artists(&["Tyler, The Creator"]);
        assert_eq!(
            excepted.values(&["Tyler, The Creator"], false),
            ["Tyler, The Creator"]
        );
        // Anywhere in the value, compared case-insensitively.
        assert_eq!(
            excepted.values(&["Kali Uchis, tyler, the creator & Bootsy Collins"], false),
            ["Kali Uchis", "tyler, the creator", "Bootsy Collins"]
        );
        // Only as a whole piece: a longer name that starts the same still splits.
        assert_eq!(
            excepted.values(&["Tyler, The Creatorz"], false),
            ["Tyler", "The Creatorz"]
        );
        // Accents and spacing don't matter either.
        assert_eq!(
            artists(&["Earth, Wind & Fire"]).values(&["Earth,  Wind & Fíre"], false),
            ["Earth,  Wind & Fíre"]
        );
    }

    #[test]
    fn native_multi_values_are_never_split() {
        assert_eq!(
            artists(NONE).values(&["Tyler, The Creator", "Kali Uchis"], true),
            ["Tyler, The Creator", "Kali Uchis"]
        );
    }

    #[test]
    fn pieces_are_trimmed_and_empty_ones_dropped() {
        assert_eq!(
            Splitter::new(&[" / "], NONE).values(&["  House /  / Techno  ", "  "], false),
            ["House", "Techno"]
        );
        assert!(artists(NONE).values(&[""], false).is_empty());
    }

    #[test]
    fn duplicates_are_dropped_case_insensitively_keeping_order() {
        assert_eq!(
            artists(NONE).values(&["Fred again.., KETTAMA, fred AGAIN.., Kettama"], false),
            ["Fred again..", "KETTAMA"]
        );
        assert_eq!(
            Splitter::new(&[" / "], NONE).values(&["Techno", "techno", "House"], true),
            ["Techno", "House"]
        );
    }

    #[test]
    fn without_separators_values_are_kept_whole() {
        assert_eq!(Splitter::new(NONE, NONE).values(&["A, B"], false), ["A, B"]);
        assert_eq!(
            Splitter::new(&[""], NONE).values(&["A, B"], false),
            ["A, B"]
        );
    }

    #[test]
    fn multibyte_text_splits_on_character_boundaries() {
        assert_eq!(
            Splitter::new(&["・"], NONE).values(&["坂本龍一・細野晴臣"], false),
            ["坂本龍一", "細野晴臣"]
        );
    }
}
