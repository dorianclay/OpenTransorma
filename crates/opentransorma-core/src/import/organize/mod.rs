//! Organizing imported files (docs/spec/import.md#organizing, #134): where in the Root
//! Folder each staged file goes, following the folder and file naming the Library
//! already uses.
//!
//! A **pattern** is a small template of root-relative folders and a file name, such as
//! `{album artist}/{album}/[{track:2} ]{title}` (the extension is added):
//!
//! - `{album artist}`, `{artist}`, `{album}`, `{title}`, `{year}`, `{track}`, `{disc}`,
//!   `{genre}`; `{track:2}` pads with zeros to two digits. `{album artist}` is the
//!   compilations folder's name for a compilation, else the Album Artist, else the
//!   first Artist; `{disc}` is empty unless the Album has several discs.
//! - `[…]` is shown only when every field directly inside it has a value.
//! - `/` separates folders; a folder that comes out empty is left out. `\` takes the next
//!   character as it is (`\[`).
//!
//! The Library's own pattern is learned from its Songs' paths and Tags ([`learn`]); the
//! user may replace it with their own, stored per Library. Every name is made valid on
//! macOS, Windows and Linux ([`clean_component`]).

mod learn;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::facets::{VARIOUS_ARTISTS, album_key};
use crate::library::Library;

pub use learn::{Learned, learn};

/// The pattern used when the Library has no clear one: `Album Artist/Album/NN Title.ext`.
pub const FALLBACK_TEMPLATE: &str = "{album artist}/{album}/[{track:2} ]{title}";

/// Where the user's own pattern is kept, in `library_setting`.
const SETTING: &str = "import.pattern";

/// Characters some system refuses in a file or folder name.
pub(crate) const INVALID: &[char] = &['/', '\\', ':', '*', '?', '"', '<', '>', '|'];

/// Folder names longer than this (in bytes) are shortened.
const MAX_FOLDER_BYTES: usize = 120;
/// File names (without the extension) longer than this (in bytes) are shortened, which
/// leaves room for " (2)" and the extension within the 255 every system allows.
const MAX_FILE_BYTES: usize = 150;

/// Names Windows reserves for devices, with or without an extension.
const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
    "COM8", "COM9", "LPT0", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PatternError {
    #[error("The pattern is empty.")]
    Empty,
    #[error(
        "There is no {{{0}}} field: use album artist, artist, album, title, year, track, disc or genre."
    )]
    UnknownField(String),
    #[error("A {{ has no closing }}.")]
    UnclosedField,
    #[error("A ] or }} has nothing to close.")]
    Unopened,
    #[error("A [ has no closing ].")]
    UnclosedOptional,
    #[error("A / can't be inside [ ].")]
    FolderInOptional,
    #[error("\"{0}\" can't be in a file or folder name.")]
    InvalidCharacter(char),
    #[error("A folder name is empty, or is . or ..")]
    EmptyFolder,
    #[error("The file name needs at least one field, such as {{title}}.")]
    NoFieldInFileName,
}

/// A field a pattern can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    AlbumArtist,
    Artist,
    Album,
    Title,
    Year,
    Track,
    Disc,
    Genre,
}

impl Field {
    fn parse(name: &str) -> Option<Self> {
        let name: String = name
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        Some(match name.as_str() {
            "album artist" | "albumartist" => Self::AlbumArtist,
            "artist" => Self::Artist,
            "album" => Self::Album,
            "title" => Self::Title,
            "year" => Self::Year,
            "track" | "track number" => Self::Track,
            "disc" | "disc number" => Self::Disc,
            "genre" => Self::Genre,
            _ => return None,
        })
    }

    fn words(self) -> &'static str {
        match self {
            Self::AlbumArtist => "album artist",
            Self::Artist => "artist",
            Self::Album => "album",
            Self::Title => "title",
            Self::Year => "year",
            Self::Track => "track number",
            Self::Disc => "disc number",
            Self::Genre => "genre",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    Field {
        field: Field,
        pad: usize,
    },
    /// Shown only when every field directly inside has a value.
    Optional(Vec<Part>),
}

/// A parsed pattern: its folders, then its file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Template {
    components: Vec<Vec<Part>>,
}

fn flush(text: &mut String, parts: &mut Vec<Part>) {
    if !text.is_empty() {
        parts.push(Part::Text(std::mem::take(text)));
    }
}

/// Parses components without checking the result is a usable pattern.
fn parse_components(template: &str) -> Result<Vec<Vec<Part>>, PatternError> {
    let mut components = Vec::new();
    let mut stack: Vec<Vec<Part>> = vec![Vec::new()];
    let mut text = String::new();
    let mut chars = template.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(n) if INVALID.contains(&n) || n.is_control() => {
                    return Err(PatternError::InvalidCharacter(n));
                }
                Some(n) => text.push(n),
                None => return Err(PatternError::InvalidCharacter('\\')),
            },
            '{' => {
                let mut name = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(c) => name.push(c),
                        None => return Err(PatternError::UnclosedField),
                    }
                }
                let (name, pad) = match name.split_once(':') {
                    Some((name, pad)) => (
                        name,
                        pad.trim()
                            .parse::<usize>()
                            .ok()
                            .filter(|p| *p <= 4)
                            .ok_or_else(|| PatternError::UnknownField(format!("{name}:{pad}")))?,
                    ),
                    None => (name.as_str(), 0),
                };
                let field = Field::parse(name)
                    .ok_or_else(|| PatternError::UnknownField(name.trim().to_owned()))?;
                let parts = stack.last_mut().expect("never empty");
                flush(&mut text, parts);
                parts.push(Part::Field { field, pad });
            }
            '}' => return Err(PatternError::Unopened),
            '[' => {
                flush(&mut text, stack.last_mut().expect("never empty"));
                stack.push(Vec::new());
            }
            ']' => {
                if stack.len() == 1 {
                    return Err(PatternError::Unopened);
                }
                let mut group = stack.pop().expect("checked");
                flush(&mut text, &mut group);
                stack
                    .last_mut()
                    .expect("never empty")
                    .push(Part::Optional(group));
            }
            '/' => {
                if stack.len() > 1 {
                    return Err(PatternError::FolderInOptional);
                }
                flush(&mut text, &mut stack[0]);
                components.push(std::mem::take(&mut stack[0]));
            }
            c if INVALID.contains(&c) || c.is_control() => {
                return Err(PatternError::InvalidCharacter(c));
            }
            c => text.push(c),
        }
    }
    if stack.len() > 1 {
        return Err(PatternError::UnclosedOptional);
    }
    flush(&mut text, &mut stack[0]);
    components.push(stack.pop().expect("one left"));
    Ok(components)
}

fn has_field(parts: &[Part]) -> bool {
    parts.iter().any(|p| match p {
        Part::Field { .. } => true,
        Part::Optional(g) => has_field(g),
        Part::Text(_) => false,
    })
}

impl Template {
    pub(crate) fn parse(template: &str) -> Result<Self, PatternError> {
        let trimmed = template.trim().trim_matches('/');
        if trimmed.is_empty() {
            return Err(PatternError::Empty);
        }
        let components = parse_components(trimmed)?;
        for parts in &components {
            if !has_field(parts) {
                let text: String = parts
                    .iter()
                    .filter_map(|p| match p {
                        Part::Text(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect();
                if matches!(text.trim(), "" | "." | "..") {
                    return Err(PatternError::EmptyFolder);
                }
            }
        }
        if !components.last().is_some_and(|c| has_field(c)) {
            return Err(PatternError::NoFieldInFileName);
        }
        Ok(Self { components })
    }

    /// The pattern in words: "Folders: album artist › album. File names: track number
    /// and title."
    pub(crate) fn words(&self, compilations: &str) -> String {
        let (file, folders) = self.components.split_last().expect("never empty");
        let mut out = String::new();
        if folders.is_empty() {
            out.push_str("No folders");
        } else {
            out.push_str("Folders: ");
            let names: Vec<String> = folders.iter().map(|c| component_words(c)).collect();
            out.push_str(&names.join(" › "));
        }
        let _ = write!(out, ". File names: {}.", component_words(file));
        if self.uses(Field::AlbumArtist) {
            let _ = write!(out, " Compilations go in “{compilations}”.");
        }
        out
    }

    fn uses(&self, field: Field) -> bool {
        fn walk(parts: &[Part], field: Field) -> bool {
            parts.iter().any(|p| match p {
                Part::Field { field: f, .. } => *f == field,
                Part::Optional(g) => walk(g, field),
                Part::Text(_) => false,
            })
        }
        self.components.iter().any(|c| walk(c, field))
    }
}

fn fields_of(parts: &[Part], out: &mut Vec<Field>) {
    for p in parts {
        match p {
            Part::Field { field, .. } => out.push(*field),
            Part::Optional(g) => fields_of(g, out),
            Part::Text(_) => {}
        }
    }
}

fn component_words(parts: &[Part]) -> String {
    let mut fields = Vec::new();
    fields_of(parts, &mut fields);
    let words: Vec<String> = fields
        .iter()
        .map(|f| match f {
            Field::Disc => "disc number (multi-disc albums only)".to_owned(),
            f => f.words().to_owned(),
        })
        .collect();
    match words.as_slice() {
        [] => "fixed".to_owned(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The values a pattern is filled with, for one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Values {
    pub album_artist: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub title: Option<String>,
    pub genre: Option<String>,
    pub year: Option<i64>,
    pub track: Option<i64>,
    /// Only when the Album has several discs.
    pub disc: Option<i64>,
    pub compilation: bool,
}

/// How names are filled: the compilations folder and what each invalid character
/// becomes.
#[derive(Debug, Clone, Default)]
pub(crate) struct Naming {
    pub compilations: String,
    pub replacements: BTreeMap<char, String>,
}

impl Naming {
    fn of(pattern: &Pattern) -> Self {
        Self {
            compilations: pattern.compilations.clone(),
            replacements: pattern
                .replacements
                .iter()
                .filter_map(|(k, v)| Some((k.chars().next()?, v.clone())))
                .collect(),
        }
    }

    /// A Tag value with every character some system refuses replaced.
    fn clean(&self, value: &str) -> String {
        let mut out = String::with_capacity(value.len());
        for c in value.trim().chars() {
            if INVALID.contains(&c) {
                out.push_str(self.replacements.get(&c).map_or("_", String::as_str));
            } else if !c.is_control() {
                out.push(c);
            }
        }
        out
    }

    fn value(&self, field: Field, pad: usize, v: &Values) -> String {
        let text = |s: &Option<String>| {
            s.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let number = |n: Option<i64>| n.map_or(String::new(), |n| format!("{n:0pad$}"));
        let raw = match field {
            Field::AlbumArtist if v.compilation => Some(self.compilations.clone()),
            Field::AlbumArtist => Some(
                text(&v.album_artist)
                    .or_else(|| text(&v.artist))
                    .unwrap_or_else(|| "Unknown Artist".into()),
            ),
            Field::Artist => Some(
                text(&v.artist)
                    .or_else(|| text(&v.album_artist))
                    .unwrap_or_else(|| "Unknown Artist".into()),
            ),
            Field::Album => Some(text(&v.album).unwrap_or_else(|| "Unknown Album".into())),
            Field::Title => text(&v.title),
            Field::Genre => text(&v.genre),
            Field::Year => return number(v.year),
            Field::Track => return number(v.track),
            Field::Disc => return number(v.disc),
        };
        raw.map_or(String::new(), |s| self.clean(&s))
    }

    /// Renders parts; the flag says every field directly inside had a value.
    fn render(&self, parts: &[Part], v: &Values, out: &mut String) -> bool {
        let mut complete = true;
        for part in parts {
            match part {
                Part::Text(t) => out.push_str(t),
                Part::Field { field, pad } => {
                    let value = self.value(*field, *pad, v);
                    complete &= !value.is_empty();
                    out.push_str(&value);
                }
                Part::Optional(group) => {
                    let mut inner = String::new();
                    if self.render(group, v, &mut inner) {
                        out.push_str(&inner);
                    }
                }
            }
        }
        complete
    }

    /// One folder (or, with `file`, the file name without its extension), cleaned.
    fn component(&self, parts: &[Part], v: &Values, file: bool) -> String {
        let mut out = String::new();
        self.render(parts, v, &mut out);
        clean_component(
            &out,
            if file {
                MAX_FILE_BYTES
            } else {
                MAX_FOLDER_BYTES
            },
        )
    }

    /// The root-relative path for `v`, without the extension.
    fn path(&self, template: &Template, v: &Values) -> String {
        let (file, folders) = template.components.split_last().expect("never empty");
        let mut out = String::new();
        for folder in folders {
            let name = self.component(folder, v, false);
            if !name.is_empty() {
                out.push_str(&name);
                out.push('/');
            }
        }
        let name = self.component(file, v, true);
        out.push_str(if name.is_empty() { "Untitled" } else { &name });
        out
    }
}

/// A file or folder name valid on macOS, Windows and Linux: characters some system
/// refuses are replaced with `_`, no leading dot (it would be hidden), no trailing dots
/// or spaces (Windows drops them), no name Windows reserves (`CON`, `LPT1`…), and at most
/// `max_bytes` long. Empty if nothing is left.
pub fn clean_component(name: &str, max_bytes: usize) -> String {
    let replaced: String = name
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if INVALID.contains(&c) { '_' } else { c })
        .collect();
    let mut out = trim_ends(&replaced).to_owned();
    if out.len() > max_bytes {
        let mut end = max_bytes;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out = trim_ends(&out).to_owned();
    }
    let stem = out.split('.').next().unwrap_or_default().trim_end();
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
        out.insert(stem.len(), '_');
    }
    out
}

fn trim_ends(s: &str) -> &str {
    s.trim_start_matches(|c: char| c == '.' || c.is_whitespace())
        .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
}

/// A destination the user typed, made valid: root-relative, each name cleaned, `..`
/// refused, and the file's extension added if it lacks it. `None` for an empty one.
pub fn clean_destination(
    destination: &str,
    extension: &str,
) -> Result<Option<String>, PatternError> {
    let parts: Vec<&str> = destination
        .split(['/', '\\'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return Ok(None);
    }
    if parts.contains(&"..") {
        return Err(PatternError::EmptyFolder);
    }
    let (file, folders) = parts.split_last().expect("not empty");
    let mut out: Vec<String> = folders
        .iter()
        .map(|f| clean_component(f, MAX_FOLDER_BYTES))
        .filter(|f| !f.is_empty())
        .collect();
    let suffix = format!(".{extension}");
    let stem = if !extension.is_empty() && file.to_lowercase().ends_with(&suffix) {
        &file[..file.len() - suffix.len()]
    } else {
        file
    };
    let stem = clean_component(stem, MAX_FILE_BYTES);
    let stem = if stem.is_empty() {
        "Untitled".into()
    } else {
        stem
    };
    out.push(if extension.is_empty() {
        stem
    } else {
        format!("{stem}.{extension}")
    });
    Ok(Some(out.join("/")))
}

/// A pattern with how its names are filled. Stored per Library when the user sets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pattern {
    pub template: String,
    /// The folder `{album artist}` becomes for a compilation.
    pub compilations: String,
    /// What each character some system refuses becomes (`":" → "_"`); `_` if not listed.
    #[serde(default)]
    pub replacements: BTreeMap<String, String>,
}

impl Pattern {
    pub fn fallback() -> Self {
        Self {
            template: FALLBACK_TEMPLATE.to_owned(),
            compilations: VARIOUS_ARTISTS.to_owned(),
            replacements: BTreeMap::new(),
        }
    }
}

/// Where the pattern in use came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PatternSource {
    /// Learned from the Library's Songs.
    Learned,
    /// The Library has no clear pattern: `Album Artist/Album/NN Title.ext`.
    Fallback,
    /// The user's own.
    Custom,
}

/// The pattern as the Import page shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PatternView {
    pub template: String,
    pub compilations: String,
    /// The pattern in plain words.
    pub words: String,
    pub source: PatternSource,
    /// Songs looked at to learn it, and how many it explains.
    pub checked: usize,
    pub explained: usize,
    /// `explained / checked`.
    pub confidence: f64,
    /// The learned (or fallback) pattern, for **Use the learned pattern**.
    pub learned_template: String,
}

/// The user's own pattern for this Library, if they set one.
pub fn custom_pattern(library: &Library) -> rusqlite::Result<Option<Pattern>> {
    let json: Option<String> = library
        .conn()
        .query_row(
            "SELECT value FROM library_setting WHERE key = ?1",
            [SETTING],
            |r| r.get(0),
        )
        .optional()?;
    Ok(json
        .and_then(|j| serde_json::from_str::<Pattern>(&j).ok())
        .filter(|p| Template::parse(&p.template).is_ok()))
}

/// Stores the user's own pattern (checked first), or with `None` goes back to the
/// learned one.
pub fn set_custom_pattern(
    library: &Library,
    pattern: Option<&Pattern>,
) -> Result<(), super::ImportError> {
    library.require_read_write()?;
    match pattern {
        Some(p) => {
            Template::parse(&p.template)?;
            let json = serde_json::to_string(p).map_err(|e| super::ImportError::Io {
                path: SETTING.into(),
                source: std::io::Error::other(e),
            })?;
            library.conn().execute(
                "INSERT INTO library_setting (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                [SETTING, json.as_str()],
            )?;
        }
        None => {
            library
                .conn()
                .execute("DELETE FROM library_setting WHERE key = ?1", [SETTING])?;
        }
    }
    Ok(())
}

/// Computes destinations for staged files with one pattern.
#[derive(Debug, Clone)]
pub struct Organizer {
    template: Template,
    naming: Naming,
    view: PatternView,
    /// Album keys (see [`album_key`]) with several discs.
    multi_disc: HashSet<String>,
}

/// What a staged file's destination is computed from.
#[derive(Debug, Clone)]
pub(crate) struct FileFacts {
    pub values: Values,
    /// The Album's key, if it has an Album.
    pub album_key: Option<String>,
    /// The Tags say the Album has several discs (`2/2`, a disc total over 1).
    pub several_discs: bool,
    pub extension: String,
}

impl Organizer {
    /// An organizer for `pattern`; `learned` is what the Library's Songs gave.
    pub(crate) fn new(
        library: &Library,
        pattern: Pattern,
        source: PatternSource,
        learned: &Learned,
        files: &[FileFacts],
    ) -> rusqlite::Result<Self> {
        let template = Template::parse(&pattern.template)
            .unwrap_or_else(|_| Template::parse(FALLBACK_TEMPLATE).expect("valid"));
        let naming = Naming::of(&pattern);
        // An Album has several discs if any of its files (staged, or Songs already in
        // the Library) says so.
        let mut multi_disc = HashSet::new();
        let mut asked = HashSet::new();
        let mut stmt = library
            .conn()
            .prepare_cached("SELECT 1 FROM song WHERE album_key = ?1 AND disc_no > 1 LIMIT 1")?;
        for file in files {
            let Some(key) = &file.album_key else { continue };
            let several = file.several_discs
                || file.values.disc.is_some_and(|d| d > 1)
                || (asked.insert(key.clone())
                    && stmt.query_row([key], |_| Ok(())).optional()?.is_some());
            if several {
                multi_disc.insert(key.clone());
            }
        }
        let view = PatternView {
            words: template.words(&naming.compilations),
            template: pattern.template,
            compilations: pattern.compilations,
            source,
            checked: learned.checked,
            explained: learned.explained,
            confidence: learned.confidence,
            learned_template: learned.pattern.template.clone(),
        };
        Ok(Self {
            template,
            naming,
            view,
            multi_disc,
        })
    }

    pub fn view(&self) -> &PatternView {
        &self.view
    }

    /// The root-relative destination of a file, file name and extension included.
    pub(crate) fn destination(&self, facts: &FileFacts) -> String {
        let mut values = facts.values.clone();
        let several = facts
            .album_key
            .as_ref()
            .is_some_and(|k| self.multi_disc.contains(k));
        if !several {
            values.disc = None;
        } else if values.disc.is_none() {
            values.disc = Some(1);
        }
        let path = self.naming.path(&self.template, &values);
        if facts.extension.is_empty() {
            path
        } else {
            format!("{path}.{}", facts.extension)
        }
    }
}

/// The Album key a file would have (as the Library keys Albums).
pub(crate) fn file_album_key(v: &Values) -> Option<String> {
    let album = v
        .album
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())?;
    let by = if v.compilation {
        VARIOUS_ARTISTS
    } else {
        v.album_artist
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .or(v.artist.as_deref())
            .unwrap_or("")
    };
    Some(album_key(by, album))
}

/// Escapes text so a pattern takes it as it is (text with a character some system
/// refuses can't be in a pattern at all).
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '{' | '}' | '[' | ']') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
