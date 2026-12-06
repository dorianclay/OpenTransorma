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
//!    - `album version`;
//!    - `original`, `original mix` or `original version` (Beatport-style "Song
//!      (Original Mix)" names the original, not another version).
//! 2. It is stripped when it ends the Title, written as `(label)`, `[label]`, or after
//!    a spaced dash (` - label`, also with an en or em dash). Spaces inside the
//!    brackets don't count.
//! 3. Stripping repeats, so "Song (Album Version) [Remastered 2011]" becomes "song".
//! 4. A label is never stripped if nothing would be left: "(Remastered)" alone stays.
//!
//! Every other label is kept, because it usually names a different Recording: Radio
//! Edit, Extended Mix, Live, Remix, Acoustic, Demo, Instrumental, Single Version,
//! Original Club Mix, ...
//! Only suggestions use this key; grouping by ISRC and the user's links don't.
//!
//! **Version labels** (#129, version-link suggestions, `crate::versions`): a trailing
//! label set apart the same way is a version label when one of its words (split on
//! anything that isn't a letter or digit) is in [`VERSION_WORDS`]: "(Extended Mix)",
//! "[Radio Edit]", "(Live at Wembley)", "- Skrillex Remix", "(Acoustic Version)",
//! "(Re-Edit)". A label naming the original ("(Original Mix)") is a label of the rule
//! above, not a version label; one that also says `original` is a version label only
//! with a version word besides `mix` and `version`: "(Original Club Mix)", "(Original
//! Extended Mix)". [`version_keys`] strips them, and remaster labels among them, from the
//! end of the Title key above, repeatedly, but never down to nothing: what is left is
//! the **base** a version shares with its original. [`version_label`] gives the labels
//! as the Title spells them, for the Song page.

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

/// Words that make a trailing label a version label (folded).
pub(crate) const VERSION_WORDS: &[&str] = &[
    "remix",
    "remixed",
    "rmx",
    "mix",
    "edit",
    "reedit",
    "rework",
    "reworked",
    "version",
    "live",
    "acoustic",
    "instrumental",
    "unplugged",
    "demo",
    "dub",
    "vip",
    "bootleg",
    "extended",
    "radio",
    "club",
    "acapella",
    "cappella",
    "karaoke",
    "reprise",
    "stripped",
    "orchestral",
];

/// A Title's keys for version-link suggestions: its [`suggestion_title_key`], and its
/// base, that key without trailing version and remaster labels. The two are equal when
/// the Title has no version label.
pub(crate) fn version_keys(title: &str) -> (String, String) {
    let key = suggestion_title_key(title);
    let mut base = key.clone();
    while let Some((rest, label)) = split_bracketed(&base).or_else(|| split_dashed(&base)) {
        let (rest, label) = (rest.trim_end(), label.trim());
        if rest.is_empty() || !(is_label(label) || is_version_label(label)) {
            break;
        }
        let len = rest.len();
        base.truncate(len);
    }
    (key, base)
}

/// The version labels ending `title`, as spelled there and joined with ", ", or `None`
/// when it has none: "Song (Live) [Remastered 2011]" → "Live".
pub(crate) fn version_label(title: &str) -> Option<String> {
    let mut rest = title.trim();
    let mut labels = Vec::new();
    while let Some((head, label)) = split_bracketed(rest).or_else(|| split_dashed(rest)) {
        let head = head.trim_end();
        let folded = fold(label);
        if head.is_empty() {
            break;
        }
        if is_label(&folded) {
            // A remaster or original label: not shown, and not the end of the labels.
        } else if is_version_label(&folded) {
            labels.push(label.trim().to_owned());
        } else {
            break;
        }
        rest = head;
    }
    labels.reverse();
    (!labels.is_empty()).then(|| labels.join(", "))
}

/// Whether folded, trimmed `text` is a version label (see the module docs).
fn is_version_label(text: &str) -> bool {
    let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).collect();
    // "Original …" names the original unless another version word says otherwise.
    let original = words.contains(&"original");
    words
        .iter()
        .any(|w| VERSION_WORDS.contains(w) && !(original && matches!(*w, "mix" | "version")))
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
    if matches!(
        words.as_slice(),
        ["album", "version"] | ["original"] | ["original", "mix"] | ["original", "version"]
    ) {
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
    use super::{version_keys, version_label};

    fn base(title: &str) -> String {
        version_keys(title).1
    }

    #[test]
    fn version_labels_are_stripped_from_the_base() {
        for title in [
            "Song (Extended Mix)",
            "Song (Radio Edit)",
            "Song [Radio Edit]",
            "Song (Live)",
            "Song (Live at Wembley 1986)",
            "Song - Live",
            "Song - Skrillex Remix",
            "Song (Original Club Mix)",
            "Song (Original Extended Mix)",
            "Song (Original Dub)",
            "Song - Original Radio Edit",
            "Song (Acoustic Version)",
            "Song (Instrumental)",
            "Song (Re-Edit)",
            "Song (VIP)",
            "Song (Dub)",
            "Song (Live) [Remastered 2011]",
            "Song (Remastered 2011) (Live)",
            "Song (Live) (Acoustic)",
            "SONG (EXTENDED MIX)",
        ] {
            assert_eq!(base(title), "song", "{title}");
        }
    }

    #[test]
    fn titles_without_a_version_label_are_their_own_base() {
        for (title, key) in [
            ("Song", "song"),
            ("Song (Remastered 2011)", "song"),
            ("Song (feat. Someone)", "song (feat. someone)"),
            ("Song (Part 2)", "song (part 2)"),
            ("Song - Interlude", "song - interlude"),
            ("Mixtape", "mixtape"),
            ("Song (Original Mix)", "song"),
            ("Song - Original Version", "song"),
            ("Song (Original)", "song"),
        ] {
            assert_eq!(
                version_keys(title),
                (key.to_owned(), key.to_owned()),
                "{title}"
            );
        }
    }

    #[test]
    fn a_title_that_is_only_a_version_label_is_kept() {
        assert_eq!(base("(Live)"), "(live)");
        assert_eq!(base("Live"), "live");
        assert_eq!(base("Remix"), "remix");
        assert_eq!(base("[Intro] (Extended Mix)"), "[intro]");
    }

    #[test]
    fn version_labels_are_shown_as_spelled() {
        assert_eq!(
            version_label("Song (Extended Mix)").as_deref(),
            Some("Extended Mix")
        );
        assert_eq!(
            version_label("Song - Skrillex Remix").as_deref(),
            Some("Skrillex Remix")
        );
        assert_eq!(
            version_label("Song (Live) [Remastered 2011]").as_deref(),
            Some("Live")
        );
        assert_eq!(
            version_label("Song (Live) (Acoustic)").as_deref(),
            Some("Live, Acoustic")
        );
        assert_eq!(version_label("Song"), None);
        assert_eq!(version_label("Song (Remastered)"), None);
        assert_eq!(version_label("Song (Remastered Version)"), None);
        assert_eq!(version_label("Song (Original Mix)"), None);
        assert_eq!(
            version_label("Song (Original Extended Mix)").as_deref(),
            Some("Original Extended Mix")
        );
        assert_eq!(version_label("(Live)"), None);
    }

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
            "Song (Original Mix)",
            "Song [Original Mix]",
            "Song - Original Mix",
            "Song (ORIGINAL MIX)",
            "Song (Original Version)",
            "Song (Original)",
            "Song (Original Mix) [Remastered 2011]",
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
            ("Song (Original Club Mix)", "song (original club mix)"),
            (
                "Song (Original Extended Mix)",
                "song (original extended mix)",
            ),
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
