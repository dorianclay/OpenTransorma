//! Guards #131: messages the core and app crates send to the UI write the kinds of
//! thing (song, album, playlist, queue, library…) in lower case mid-sentence, as the UI
//! does. The capitalized glossary terms (GLOSSARY.md) belong in docs, comments and
//! code, not in what the user reads.
//!
//! This scans the string literals in the non-test sources of `opentransorma-core` and
//! the Tauri app crate, leaving out comments, test modules and log, panic, `expect` and
//! assert messages, which only developers read.

use std::path::{Path, PathBuf};

/// Glossary words for kinds of thing, longest first so "Root Folder" wins over a
/// shorter match.
const WORDS: &[&str] = &[
    "Housekeeping Crate",
    "Listening History",
    "Root Folder",
    "Album Artist",
    "Cloud-only",
    "Unimportable",
    "Recordings",
    "Recording",
    "Separators",
    "Separator",
    "Snapshots",
    "Snapshot",
    "Libraries",
    "Playlists",
    "Playlist",
    "Versions",
    "Version",
    "Library",
    "Missing",
    "Artists",
    "Artist",
    "Albums",
    "Album",
    "Facets",
    "Facet",
    "Genres",
    "Genre",
    "Styles",
    "Style",
    "Queues",
    "Queue",
    "Crates",
    "Crate",
    "Songs",
    "Song",
    "Plays",
    "Play",
    "Tags",
    "Tag",
    "DJ Data",
];

/// Proper names that happen to contain a glossary word: tag values, not prose.
const ALLOWED: &[&str] = &["Various Artists", "Unknown Artist", "Unknown Album"];

/// Calls whose string arguments only developers read.
const DEVELOPER_ONLY: &[&str] = &[
    "trace",
    "debug",
    "info",
    "warn",
    "error",
    "panic",
    "expect",
    "unreachable",
    "todo",
    "unimplemented",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_struct",
    "println",
    "eprintln",
];

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" {
                sources(&path, out);
            }
        } else if name.ends_with(".rs") && name != "tests.rs" {
            out.push(path);
        }
    }
}

/// A string literal's text, and whether a developer-only call encloses it.
struct Literal {
    line: usize,
    text: String,
    developer_only: bool,
}

/// The string literals of a Rust source file, outside comments and `#[cfg(test)] mod`s.
fn literals(src: &str) -> Vec<Literal> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line = 1;
    // One entry per open bracket: whether a developer-only call opened it.
    let mut stack: Vec<bool> = Vec::new();
    let mut last_word = String::new();
    // Brace depth at which a test module ends, while inside one.
    let mut skip_until: Option<usize> = None;
    let mut cfg_test = false;
    // The last character outside strings and comments, to tell `#[error("…")]` (a
    // message the user can see) from `log::error!("…")`.
    let mut prev = ' ';
    while i < b.len() {
        let c = b[i];
        if c == '\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        // Comments.
        if c == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && b.get(i + 1) == Some(&'*') {
            let mut depth = 0;
            while i < b.len() {
                if b[i] == '/' && b.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if b[i] == '*' && b.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    if b[i] == '\n' {
                        line += 1;
                    }
                    i += 1;
                }
            }
            continue;
        }
        // Strings: "…", r"…", r#"…"#, b"…".
        let raw = c == 'r' && matches!(b.get(i + 1), Some('"') | Some('#'));
        let byte = c == 'b' && matches!(b.get(i + 1), Some('"') | Some('r'));
        if c == '"' || raw || byte {
            let start_line = line;
            let mut j = i;
            if b[j] == 'b' {
                j += 1;
            }
            let is_raw = b[j] == 'r';
            if is_raw {
                j += 1;
            }
            let mut hashes = 0;
            while b.get(j) == Some(&'#') {
                hashes += 1;
                j += 1;
            }
            if b.get(j) != Some(&'"') {
                // An identifier starting with r or b.
                last_word = word_at(&b, &mut i);
                continue;
            }
            j += 1;
            let mut text = String::new();
            loop {
                let d = b[j];
                if d == '\n' {
                    line += 1;
                }
                if !is_raw && d == '\\' {
                    let e = b[j + 1];
                    if e == '\n' {
                        // A line continuation: the next line's indent is dropped.
                        line += 1;
                        j += 2;
                        while b[j].is_whitespace() {
                            if b[j] == '\n' {
                                line += 1;
                            }
                            j += 1;
                        }
                        continue;
                    }
                    text.push(if e == 'n' { '\n' } else { e });
                    j += 2;
                    continue;
                }
                if d == '"' && (0..hashes).all(|k| b.get(j + 1 + k) == Some(&'#')) {
                    j += 1 + hashes;
                    break;
                }
                text.push(d);
                j += 1;
            }
            i = j;
            if skip_until.is_none() && !byte {
                out.push(Literal {
                    line: start_line,
                    text,
                    developer_only: stack.iter().any(|&d| d),
                });
            }
            last_word.clear();
            prev = '"';
            continue;
        }
        // Char literals and lifetimes.
        if c == '\'' {
            if b.get(i + 1) == Some(&'\\') {
                i += 2;
                while b[i] != '\'' {
                    i += 1;
                }
                i += 1;
            } else if b.get(i + 2) == Some(&'\'') {
                i += 3;
            } else {
                i += 1;
            }
            continue;
        }
        if c.is_alphanumeric() || c == '_' {
            let word = word_at(&b, &mut i);
            if word == "mod" && cfg_test && skip_until.is_none() {
                // Skip to this module's `{` (or `;` for a file module).
                while i < b.len() && b[i] != '{' && b[i] != ';' {
                    i += 1;
                }
                if b.get(i) == Some(&'{') {
                    skip_until = Some(stack.len());
                    stack.push(false);
                }
                i += 1;
                cfg_test = false;
                continue;
            }
            last_word = if prev == '[' { String::new() } else { word };
            prev = 'a';
            continue;
        }
        if c == '#' && b[i..].iter().take(12).collect::<String>() == "#[cfg(test)]" {
            cfg_test = true;
            i += 12;
            continue;
        }
        match c {
            '(' | '[' | '{' => {
                let called = c == '(' && DEVELOPER_ONLY.contains(&last_word.as_str());
                stack.push(called);
            }
            ')' | ']' | '}' => {
                stack.pop();
                if skip_until == Some(stack.len()) {
                    skip_until = None;
                }
            }
            '!' => {
                prev = c;
                i += 1;
                continue;
            }
            _ => {}
        }
        last_word.clear();
        prev = c;
        i += 1;
    }
    out
}

fn word_at(b: &[char], i: &mut usize) -> String {
    let mut w = String::new();
    while *i < b.len() && (b[*i].is_alphanumeric() || b[*i] == '_') {
        w.push(b[*i]);
        *i += 1;
    }
    w
}

/// The glossary words capitalized mid-sentence in `text`: after a word and a space, or
/// after an opening parenthesis.
fn capitalized_mid_sentence(text: &str) -> Vec<&'static str> {
    let mut found = Vec::new();
    for (at, _) in text.char_indices() {
        let rest = &text[at..];
        let Some(word) = WORDS.iter().find(|w| {
            rest.starts_with(**w)
                && !rest[w.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_')
        }) else {
            continue;
        };
        let before = &text[..at];
        let mid = before.ends_with('(')
            || before
                .strip_suffix(char::is_whitespace)
                .and_then(|b| b.trim_end().chars().last())
                .is_some_and(|c| c.is_alphanumeric() || ",;:'’&}".contains(c));
        if mid && !before.ends_with(char::is_alphanumeric) {
            found.push(*word);
        }
    }
    found
}

#[test]
fn messages_for_the_ui_do_not_capitalize_kinds_of_thing() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    sources(&root.join("src"), &mut files);
    sources(&root.join("../../app/src-tauri/src"), &mut files);
    assert!(files.len() > 50, "found the sources");

    let mut offenders = Vec::new();
    for file in &files {
        let src = std::fs::read_to_string(file).unwrap().replace("\r\n", "\n");
        for lit in literals(&src) {
            if lit.developer_only || ALLOWED.iter().any(|a| lit.text.contains(a)) {
                continue;
            }
            let words = capitalized_mid_sentence(&lit.text);
            if !words.is_empty() {
                offenders.push(format!(
                    "{}:{}: {:?} in {:?}",
                    file.strip_prefix(root).unwrap_or(file).display(),
                    lit.line,
                    words,
                    lit.text
                ));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "write these in lower case mid-sentence (#131):\n{}",
        offenders.join("\n")
    );
}

#[test]
fn the_check_finds_capitals_mid_sentence_only() {
    assert_eq!(capitalized_mid_sentence("no Library is open"), ["Library"]);
    assert_eq!(
        capitalized_mid_sentence("only an Album, Artist or Genre"),
        ["Album", "Artist", "Genre"]
    );
    assert_eq!(
        capitalized_mid_sentence("Couldn't open the Root Folder"),
        ["Root Folder"]
    );
    assert_eq!(capitalized_mid_sentence("a copy (Missing)"), ["Missing"]);
    assert!(capitalized_mid_sentence("Missing: its file can no longer be found").is_empty());
    assert!(capitalized_mid_sentence("Songs. Albums follow").is_empty());
    assert!(capitalized_mid_sentence("no library is open").is_empty());
    assert!(capitalized_mid_sentence("MySong").is_empty());

    let src = "#[error(\"no Library\")]\nfn f() {\n    log::warn!(\"the Library\");\n    let s = \"the Queue\"; // the Song\n}\n#[cfg(test)]\nmod tests {\n    const A: &str = \"the Album\";\n}\nconst B: &str = \"a Play\";\n";
    let found: Vec<(String, bool)> = literals(src)
        .into_iter()
        .map(|l| (l.text, l.developer_only))
        .collect();
    assert_eq!(
        found,
        [
            ("no Library".to_owned(), false),
            ("the Library".to_owned(), true),
            ("the Queue".to_owned(), false),
            ("a Play".to_owned(), false),
        ]
    );
}
