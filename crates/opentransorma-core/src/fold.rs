//! Folding text into a comparison key, so that spellings differing only in case,
//! accents or spacing compare equal.
//!
//! The rule, applied to every character:
//!
//! 1. **Compatibility decomposition (NFKD):** `é` → `e` + combining acute, `ﬁ` → `fi`,
//!    full-width `Ａ` → `A`, `²` → `2`.
//! 2. **Combining marks are dropped**, so accents and diacritics don't count
//!    (`Beyoncé` = `Beyonce`, `Mötley` = `Motley`).
//! 3. **Lower case**, using Unicode's full lower-casing.
//! 4. **Letters that don't decompose are spelled out:** `ß` → `ss`, `æ` → `ae`,
//!    `œ` → `oe`, `ø` → `o`, `ł` → `l`, `đ` → `d`, `ð` → `d`, `þ` → `th`, `ı` → `i`.
//! 5. **Whitespace:** any run of whitespace becomes one space, and leading and trailing
//!    whitespace is removed.
//!
//! Punctuation is kept: `AC/DC` and `ACDC` are different keys, and so are `&` and `and`
//! (treating those alike is the Housekeeping Crate's spelling-variant check, not the key).
//!
//! The same fold keys Facet values, Albums and Split Exceptions, and is meant for search
//! too, so a query matches whatever the Library shows.

use unicode_normalization::char::{decompose_compatible, is_combining_mark};

/// Folds `text` into its comparison key (see the module docs for the rule).
pub fn fold(text: &str) -> String {
    let mut folder = Folder::with_capacity(text.len());
    for c in text.chars() {
        folder.push(c);
    }
    folder.finish()
}

/// Folds character by character, so a caller can compare a prefix of a longer string
/// against a folded key without folding the whole string.
#[derive(Debug, Default)]
pub(crate) struct Folder {
    out: String,
    /// A whitespace run is pending: written as one space before the next character.
    space: bool,
}

impl Folder {
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        Self {
            out: String::with_capacity(capacity),
            space: false,
        }
    }

    pub(crate) fn push(&mut self, c: char) {
        if c.is_whitespace() {
            self.space = !self.out.is_empty();
            return;
        }
        decompose_compatible(c, |d| {
            if is_combining_mark(d) {
                return;
            }
            if self.space {
                self.out.push(' ');
                self.space = false;
            }
            match d {
                'ß' | 'ẞ' => self.out.push_str("ss"),
                'æ' | 'Æ' => self.out.push_str("ae"),
                'œ' | 'Œ' => self.out.push_str("oe"),
                'ø' | 'Ø' => self.out.push('o'),
                'ł' | 'Ł' => self.out.push('l'),
                'đ' | 'Đ' | 'ð' | 'Ð' => self.out.push('d'),
                'þ' | 'Þ' => self.out.push_str("th"),
                'ı' => self.out.push('i'),
                _ => self.out.extend(d.to_lowercase()),
            }
        });
    }

    /// What has been folded so far, without any pending trailing space.
    pub(crate) fn as_str(&self) -> &str {
        &self.out
    }

    pub(crate) fn finish(self) -> String {
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::fold;

    #[test]
    fn case_is_ignored() {
        assert_eq!(fold("Album of the Year"), fold("album of the year"));
        assert_eq!(fold("KETTAMA"), "kettama");
        assert_eq!(fold("ΜΟΥΣΙΚΗ"), fold("μουσικη"));
    }

    #[test]
    fn accents_are_ignored() {
        assert_eq!(fold("Beyoncé"), "beyonce");
        assert_eq!(fold("Mötley Crüe"), "motley crue");
        assert_eq!(fold("Sigur Rós"), "sigur ros");
        // Already decomposed input folds the same.
        assert_eq!(fold("Beyonce\u{301}"), "beyonce");
    }

    #[test]
    fn compatibility_forms_and_special_letters_are_spelled_out() {
        assert_eq!(fold("ﬁve"), "five");
        assert_eq!(fold("ＡＢＣ"), "abc");
        assert_eq!(fold("Straße"), "strasse");
        assert_eq!(fold("Røyksopp"), "royksopp");
        assert_eq!(fold("Łona"), "lona");
        assert_eq!(fold("Sæglópur"), "saeglopur");
    }

    #[test]
    fn whitespace_runs_collapse_and_ends_are_trimmed() {
        assert_eq!(fold("  Fred   again..\t"), "fred again..");
        assert_eq!(fold(""), "");
        assert_eq!(fold("   "), "");
    }

    #[test]
    fn punctuation_is_kept() {
        assert_ne!(fold("AC/DC"), fold("ACDC"));
        assert_ne!(fold("Simon & Garfunkel"), fold("Simon and Garfunkel"));
    }
}
