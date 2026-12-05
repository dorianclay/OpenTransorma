//! The Title key Recording-link suggestions compare: the folded Title without trailing
//! remaster and album-version labels, so "Song (Remastered 2011)" is offered with
//! "Song" (docs/spec/housekeeping-crate.md, Recording-link suggestions).
//!
//! **The rule**, applied to the folded Title (so case, accents and spacing don't count):
//!
//! 1. A **label** is one of:
//!    - `remaster` or `remastered`, optionally preceded by `digital`, optionally
//!      followed by `version`, with an optional four-digit year before and/or after:
//!      "Remaster", "2011 Remaster", "Remastered 2011", "2009 Digital Remaster",
//!      "Remastered Version", "2009 Remastered Version";
//!    - `album version`.
//! 2. It is stripped when it ends the Title, written as `(label)`, `[label]`, or after
//!    a spaced dash (` - label`, also with an en or em dash). Spaces inside the
//!    brackets don't count.
//! 3. Stripping repeats, so "Song (Album Version) [Remastered 2011]" becomes "song".
//! 4. A label is never stripped if nothing would be left: "(Remastered)" alone stays.
//!
//! Every other label is kept, because it usually names a different Recording: Radio
//! Edit, Extended Mix, Live, Remix, Acoustic, Demo, Instrumental, Single Version, ...
//! Only suggestions use this key; grouping by ISRC and the user's links don't.

use crate::fold::fold;

/// The key two Songs' Titles must share to be suggested as one Recording. Empty only
/// when the Title folds to nothing.
pub(super) fn suggestion_title_key(title: &str) -> String {
    let mut key = fold(title);
    while let Some(rest) = strip_trailing_label(&key) {
        let len = rest.len();
        key.truncate(len);
    }
    key
}

/// `key` without its trailing label, if it ends with one and something is left.
fn strip_trailing_label(key: &str) -> Option<&str> {
    let (rest, label) = split_bracketed(key).or_else(|| split_dashed(key))?;
    let rest = rest.trim_end();
    (!rest.is_empty() && is_label(label.trim())).then_some(rest)
}

/// `"song (label)"` → `("song ", "label")`, also with square brackets.
fn split_bracketed(key: &str) -> Option<(&str, &str)> {
    let (inner_end, open) = if let Some(s) = key.strip_suffix(')') {
        (s, '(')
    } else {
        (key.strip_suffix(']')?, '[')
    };
    let at = inner_end.rfind(open)?;
    Some((&inner_end[..at], &inner_end[at + open.len_utf8()..]))
}

/// `"song - label"` → `("song", "label")`, with a hyphen, en dash or em dash.
fn split_dashed(key: &str) -> Option<(&str, &str)> {
    [" - ", " \u{2013} ", " \u{2014} "]
        .iter()
        .filter_map(|sep| {
            key.rfind(sep)
                .map(|at| (&key[..at], &key[at + sep.len()..]))
        })
        .max_by_key(|(rest, _)| rest.len())
}

/// Whether folded, trimmed `text` is a label (see the module docs).
fn is_label(text: &str) -> bool {
    let mut words: Vec<&str> = text.split(' ').collect();
    if words == ["album", "version"] {
        return true;
    }
    let is_year = |w: &str| w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit());
    if words.first().is_some_and(|w| is_year(w)) {
        words.remove(0);
    }
    if words.last().is_some_and(|w| is_year(w)) {
        words.pop();
    }
    if words.last() == Some(&"version") {
        words.pop();
    }
    if words.first() == Some(&"digital") {
        words.remove(0);
    }
    matches!(words.as_slice(), ["remaster" | "remastered"])
}

#[cfg(test)]
mod tests {
    use super::suggestion_title_key as key;

    #[test]
    fn remaster_labels_are_stripped() {
        for title in [
            "Song (Remaster)",
            "Song (Remastered)",
            "Song (2011 Remaster)",
            "Song (Remastered 2011)",
            "Song [Remastered 2011]",
            "Song - Remastered 2011",
            "Song - 2011 Remaster",
            "Song \u{2013} Remastered",
            "Song (2009 Digital Remaster)",
            "Song (Remastered Version)",
            "Song - 2009 Remastered Version",
            "Song (Album Version)",
            "Song - Album Version",
            "Song ( Remastered )",
        ] {
            assert_eq!(key(title), "song", "{title}");
        }
    }

    #[test]
    fn labels_are_compared_folded() {
        assert_eq!(key("Song (REMASTERED 2011)"), "song");
        assert_eq!(key("Café [Rémastered]"), "cafe");
        assert_eq!(key("Song  -  album   version"), "song");
    }

    #[test]
    fn several_trailing_labels_are_stripped() {
        assert_eq!(key("Song (Album Version) [Remastered 2011]"), "song");
        assert_eq!(key("Song - Album Version (2011 Remaster)"), "song");
    }

    #[test]
    fn other_labels_are_kept() {
        for (title, kept) in [
            ("Song (Radio Edit)", "song (radio edit)"),
            ("Song (Extended Mix)", "song (extended mix)"),
            ("Song (Live)", "song (live)"),
            ("Song - Live", "song - live"),
            ("Song (Remix)", "song (remix)"),
            ("Song (Acoustic)", "song (acoustic)"),
            ("Song (Demo)", "song (demo)"),
            ("Song (Instrumental)", "song (instrumental)"),
            ("Song (Single Version)", "song (single version)"),
            ("Song (Live) [Remastered 2011]", "song (live)"),
            ("Song (Remastered Live)", "song (remastered live)"),
            ("Song (Remastered 2011 Mix)", "song (remastered 2011 mix)"),
        ] {
            assert_eq!(key(title), kept, "{title}");
        }
    }

    #[test]
    fn labels_must_end_the_title_and_be_set_apart() {
        assert_eq!(key("Remastered Song"), "remastered song");
        assert_eq!(key("Song Remastered"), "song remastered");
        assert_eq!(key("Song (Remastered) Again"), "song (remastered) again");
        assert_eq!(key("Song-Remastered"), "song-remastered");
    }

    #[test]
    fn a_title_that_is_only_a_label_is_kept() {
        assert_eq!(key("(Remastered)"), "(remastered)");
        assert_eq!(key("[Album Version] (Remastered 2011)"), "[album version]");
        assert_eq!(key("Remastered"), "remastered");
        assert_eq!(key("Album Version"), "album version");
        assert_eq!(key("- Remastered"), "- remastered");
        assert_eq!(key(""), "");
    }
}
