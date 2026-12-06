//! Learning the Library's pattern from its Songs' paths and Tags.
//!
//! A sample of the Library's Songs (at most [`SAMPLE`], spread evenly over the whole
//! Library) is read in one query. For each Song, every folder form ("album artist",
//! "year - album", "Disc 2"…) and file form ("01 Title", "1-01 Title", "Artist -
//! Title"…) is filled with its Tags and compared with its path (ignoring case and
//! Unicode normalization). Each Song votes for every pattern that gives its path exactly,
//! with whatever folders above them as a fixed prefix. The pattern with the most votes
//! wins, earlier forms first on a tie; its confidence is the share of Songs it explains.
//! Below [`CLEAR`], or with fewer than [`MIN_SONGS`] Songs, the fallback is used.
//!
//! Before that, two things are learned from the same Songs: what each character some
//! system refuses became (`AC/DC` → `AC_DC`, `What?` → `What`), and the name of the
//! folder compilations are in ("Compilations", "Various Artists").

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::Connection;
use unicode_normalization::UnicodeNormalization;

use super::{FALLBACK_TEMPLATE, INVALID, Naming, Part, Pattern, Values, escape, parse_components};
use crate::facets::VARIOUS_ARTISTS;
use crate::library::Library;

/// At most this many Songs are looked at.
pub(crate) const SAMPLE: usize = 4000;
/// A pattern must explain this share of the Songs looked at.
pub(crate) const CLEAR: f64 = 0.5;
/// Fewer Songs than this say nothing clear.
pub(crate) const MIN_SONGS: usize = 5;

/// Folder levels, most usual first (the first wins a tie).
const STRUCTURES: &[&str] = &[
    "{album artist}/{album}",
    "{artist}/{album}",
    "{album artist}/[{year} - ]{album}",
    "{album artist}/{album}[ ({year})]",
    "{album artist}/[\\[{year}\\] ]{album}",
    "{album artist}/[{year} ]{album}",
    "{artist}/[{year} - ]{album}",
    "{artist}/{album}[ ({year})]",
    "{album artist}/{year}/{album}",
    "{genre}/{album artist}/{album}",
    "{genre}/{artist}/{album}",
    "{album artist} - {album}",
    "{artist} - {album}",
    "{album}",
    "{album artist}",
    "{artist}",
    "{genre}",
    "",
];

/// Disc folders, under the Album's (none first).
const DISC_FOLDERS: &[&str] = &[
    "",
    "[Disc {disc}]",
    "[CD{disc}]",
    "[CD {disc}]",
    "[Disc{disc}]",
];

/// File names (without the extension), most usual first.
const FILE_FORMS: &[&str] = &[
    "[{track:2} ]{title}",
    "[[{disc}-]{track:2} ]{title}",
    "[[{disc}]{track:2} ]{title}",
    "[{track:2} - ]{title}",
    "[[{disc}-]{track:2} - ]{title}",
    "[{track:2}. ]{title}",
    "[{track:2}-]{title}",
    "[{track:2}_]{title}",
    "[{track} ]{title}",
    "{title}",
    "{artist} - {title}",
    "[{track:2} ]{artist} - {title}",
    "[{track:2} - ]{artist} - {title}",
    "[{track:2}. ]{artist} - {title}",
    "{artist} - {album} - [{track:2} - ]{title}",
    "{title} - {artist}",
];

/// Names compilations' folders usually have.
const COMPILATION_FOLDERS: &[&str] = &[
    "Compilations",
    "Various Artists",
    "Various",
    "VA",
    "Compilation",
    "Soundtracks",
];

/// What replacing an invalid character may give.
const REPLACEMENTS: &[&str] = &["_", "", "-", " ", " -", "'", "+"];

/// What learning found.
#[derive(Debug, Clone, PartialEq)]
pub struct Learned {
    pub pattern: Pattern,
    /// Songs looked at.
    pub checked: usize,
    /// Songs whose paths the pattern gives exactly.
    pub explained: usize,
    /// `explained / checked`.
    pub confidence: f64,
    /// The pattern is clear enough to use; else `pattern` is the fallback.
    pub clear: bool,
}

/// One Song, as learning reads it.
#[derive(Debug, Clone)]
pub(crate) struct Sample {
    pub rel_path: String,
    pub values: Values,
}

/// Learns the Library's pattern from a sample of its Songs. Reads only.
pub fn learn(library: &Library) -> rusqlite::Result<Learned> {
    Ok(learn_from(&sample(library.conn())?))
}

/// At most [`SAMPLE`] Songs whose Tags were read, spread over the Library, each with
/// its disc number only if its Album has several discs.
pub(crate) fn sample(conn: &Connection) -> rusqlite::Result<Vec<Sample>> {
    let total: i64 = conn.query_row(
        "SELECT count(*) FROM song WHERE status = 'present'",
        [],
        |r| r.get(0),
    )?;
    let step = (total / SAMPLE as i64).max(1);
    let multi: HashSet<String> = conn
        .prepare("SELECT DISTINCT album_key FROM song WHERE disc_no > 1 AND album_key IS NOT NULL")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut stmt = conn.prepare(
        "SELECT s.rel_path, s.title, s.album, s.album_artist, s.year, s.track_no, s.disc_no,
                s.is_compilation, s.album_key,
                (SELECT value FROM tag WHERE song_id = s.id AND field = 'ARTIST' ORDER BY ord LIMIT 1),
                (SELECT value FROM tag WHERE song_id = s.id AND field = 'GENRE' ORDER BY ord LIMIT 1)
         FROM song s
         WHERE s.rowid % ?1 = 0 AND s.status = 'present' AND s.tags_state = 'read'
           AND s.title IS NOT NULL
         LIMIT ?2",
    )?;
    let rows = stmt.query_map(rusqlite::params![step, SAMPLE as i64], |r| {
        let album_key: Option<String> = r.get(8)?;
        let several = album_key.as_ref().is_some_and(|k| multi.contains(k));
        let disc: Option<i64> = r.get(6)?;
        Ok(Sample {
            rel_path: r.get(0)?,
            values: Values {
                title: r.get(1)?,
                album: r.get(2)?,
                album_artist: r.get(3)?,
                year: r.get(4)?,
                track: r.get(5)?,
                disc: several.then(|| disc.unwrap_or(1)),
                compilation: r.get(7)?,
                artist: r.get(9)?,
                genre: r.get(10)?,
            },
        })
    })?;
    rows.collect()
}

/// Case- and normalization-blind form for comparing names.
fn norm(s: &str) -> String {
    s.nfc().collect::<String>().to_lowercase()
}

fn values_text(v: &Values) -> impl Iterator<Item = &str> {
    [&v.title, &v.album, &v.artist, &v.album_artist]
        .into_iter()
        .filter_map(|s| s.as_deref())
}

/// What each invalid character became in the Songs' paths: for values with one kind of
/// invalid character, the replacement whose result the path holds (the longest such).
fn learn_replacements(songs: &[Sample]) -> BTreeMap<String, String> {
    let mut tally: HashMap<(char, &str), usize> = HashMap::new();
    for song in songs {
        let mut path: Option<String> = None;
        for value in values_text(&song.values) {
            let bad: HashSet<char> = value.chars().filter(|c| INVALID.contains(c)).collect();
            let [c] = bad.into_iter().collect::<Vec<_>>()[..] else {
                continue;
            };
            let path = path.get_or_insert_with(|| norm(&song.rel_path));
            let mut best: Option<(&str, usize)> = None;
            for r in REPLACEMENTS {
                let s = norm(value.replace(c, r).trim());
                if !s.is_empty() && path.contains(&s) && best.is_none_or(|(_, len)| s.len() > len) {
                    best = Some((r, s.len()));
                }
            }
            if let Some((r, _)) = best {
                *tally.entry((c, r)).or_default() += 1;
            }
        }
    }
    let mut best: BTreeMap<char, (&str, usize)> = BTreeMap::new();
    for ((c, r), n) in tally {
        let entry = best.entry(c).or_insert((r, 0));
        let order = |r: &str| REPLACEMENTS.iter().position(|x| *x == r);
        if n > entry.1 || (n == entry.1 && order(r) < order(entry.0)) {
            *entry = (r, n);
        }
    }
    best.into_iter()
        .filter(|(_, (r, _))| *r != "_")
        .map(|(c, (r, _))| (c.to_string(), r.to_owned()))
        .collect()
}

/// The folder compilations are in: the usual name most compilations' paths have.
fn learn_compilations(songs: &[Sample]) -> String {
    let mut tally: HashMap<String, usize> = HashMap::new();
    for song in songs.iter().filter(|s| s.values.compilation) {
        let folders = song.rel_path.rsplit_once('/').map_or("", |(f, _)| f);
        if let Some(name) = folders.split('/').find(|f| {
            COMPILATION_FOLDERS
                .iter()
                .any(|c| c.eq_ignore_ascii_case(f.trim()))
        }) {
            *tally.entry(name.trim().to_owned()).or_default() += 1;
        }
    }
    tally
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        .map_or_else(|| VARIOUS_ARTISTS.to_owned(), |(name, _)| name)
}

/// A folder structure: indexes into the folder forms.
struct Structure {
    template: String,
    folders: Vec<usize>,
}

fn structures(forms: &mut Vec<(String, Vec<Part>)>) -> Vec<Structure> {
    let index = |text: &str, forms: &mut Vec<(String, Vec<Part>)>| -> usize {
        if let Some(i) = forms.iter().position(|(t, _)| t == text) {
            return i;
        }
        let parts = parse_components(text)
            .expect("built-in forms parse")
            .remove(0);
        forms.push((text.to_owned(), parts));
        forms.len() - 1
    };
    let mut out = Vec::new();
    for base in STRUCTURES {
        for disc in DISC_FOLDERS {
            if (base.is_empty() || !base.contains("{album}")) && !disc.is_empty() {
                continue;
            }
            let template: Vec<&str> = base
                .split('/')
                .chain(Some(*disc))
                .filter(|p| !p.is_empty())
                .collect();
            out.push(Structure {
                folders: template.iter().map(|t| index(t, forms)).collect(),
                template: template.join("/"),
            });
        }
    }
    out
}

/// Learns the pattern that explains the most of `songs`.
pub(crate) fn learn_from(songs: &[Sample]) -> Learned {
    let naming = Naming {
        compilations: learn_compilations(songs),
        replacements: learn_replacements(songs)
            .into_iter()
            .filter_map(|(k, v)| Some((k.chars().next()?, v)))
            .collect(),
    };
    let mut folder_forms: Vec<(String, Vec<Part>)> = Vec::new();
    let structures = structures(&mut folder_forms);
    let file_forms: Vec<Vec<Part>> = FILE_FORMS
        .iter()
        .map(|f| parse_components(f).expect("built-in forms parse").remove(0))
        .collect();

    let mut votes: HashMap<(String, usize, usize), usize> = HashMap::new();
    let mut checked = 0;
    let mut rendered = Vec::with_capacity(folder_forms.len());
    for song in songs {
        if song
            .values
            .title
            .as_deref()
            .is_none_or(|t| t.trim().is_empty())
        {
            continue;
        }
        checked += 1;
        let parts: Vec<&str> = song.rel_path.split('/').collect();
        let (file, folders) = parts.split_last().expect("split gives one");
        let stem = norm(file.rsplit_once('.').map_or(*file, |(s, _)| s));
        let files: Vec<usize> = file_forms
            .iter()
            .enumerate()
            .filter(|(_, f)| norm(&naming.component(f, &song.values, true)) == stem)
            .map(|(i, _)| i)
            .collect();
        if files.is_empty() {
            continue;
        }
        let folders_norm: Vec<String> = folders.iter().map(|f| norm(f)).collect();
        rendered.clear();
        rendered.extend(
            folder_forms
                .iter()
                .map(|(_, p)| norm(&naming.component(p, &song.values, false))),
        );
        let mut seen = HashSet::new();
        for (si, s) in structures.iter().enumerate() {
            let want: Vec<&String> = s
                .folders
                .iter()
                .map(|&i| &rendered[i])
                .filter(|r| !r.is_empty())
                .collect();
            if want.len() > folders.len() {
                continue;
            }
            let at = folders.len() - want.len();
            if folders_norm[at..].iter().ne(want.iter().copied()) {
                continue;
            }
            let prefix = folders[..at].join("/");
            if folders[..at].iter().any(|f| f.contains(INVALID)) {
                continue;
            }
            for &fi in &files {
                if seen.insert((si, fi)) {
                    *votes.entry((prefix.clone(), si, fi)).or_default() += 1;
                }
            }
        }
    }

    let best = votes
        .into_iter()
        .max_by(|((pa, sa, fa), na), ((pb, sb, fb), nb)| {
            na.cmp(nb)
                .then(sb.cmp(sa))
                .then(fb.cmp(fa))
                .then(pb.len().cmp(&pa.len()))
                .then(pb.cmp(pa))
        });
    let explained = best.as_ref().map_or(0, |(_, n)| *n);
    let confidence = if checked == 0 {
        0.0
    } else {
        explained as f64 / checked as f64
    };
    let clear = checked >= MIN_SONGS && confidence >= CLEAR;
    let template = match (&best, clear) {
        (Some(((prefix, si, fi), _)), true) => {
            let mut parts: Vec<String> = Vec::new();
            if !prefix.is_empty() {
                parts.push(escape(prefix));
            }
            if !structures[*si].template.is_empty() {
                parts.push(structures[*si].template.clone());
            }
            parts.push(FILE_FORMS[*fi].to_owned());
            parts.join("/")
        }
        _ => FALLBACK_TEMPLATE.to_owned(),
    };
    Learned {
        pattern: Pattern {
            template,
            compilations: naming.compilations.clone(),
            replacements: naming
                .replacements
                .iter()
                .map(|(c, r)| (c.to_string(), r.clone()))
                .collect(),
        },
        checked,
        explained,
        confidence,
        clear,
    }
}
