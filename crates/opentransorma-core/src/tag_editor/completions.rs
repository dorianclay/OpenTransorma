//! Completions for the tag editor (docs/spec/tag-editing.md, "Completions"): while a
//! field is typed in, the values the Library already has for it that match what has
//! been typed.
//!
//! **Where the values come from:** a field that feeds a Facet (Artist, Album Artist,
//! Genre, Style, or whichever fields the Library's Facet fields name) completes from
//! that Facet's values, so a chip completes to one Artist, not a joined credit. `ALBUM`
//! completes from the Albums' titles. A few other fields that name things shared across
//! Songs ([`TAG_FIELDS`]: Composer, Label/Publisher, Grouping…) complete from the tag
//! cache. Other fields (Title, numbers, dates, comments, custom fields) have none.
//!
//! **Matching:** what has been typed is folded ([`crate::fold`]), so case and accents
//! don't count. Values starting with it come first, then values with a word starting
//! with it ("punk" finds "Daft Punk"); each group by how many Songs use the value, most
//! first (ties alphabetical). Each value is shown in the Library's own spelling: the
//! most common among the Songs, ties to the smallest (as Facets name themselves).
//!
//! **Speed:** a field's values are listed once and kept in memory on the [`Library`],
//! so each keystroke only scans that list. The list is read again after anything has
//! been written to the Library since (SQLite's count of changed rows on the Library's
//! connection tells), and dropped when the working copy is replaced. Listing reads an
//! index only (`song_facet`'s, `song`'s by Album, or the partial index `tag_completion`
//! for the tag cache's fields); on a 100k-Song Library it takes 10–30 ms, each keystroke
//! after that well under 1 ms. The editor asks with nothing typed when a field gets the
//! focus, so the list is usually ready before the first keystroke.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;

use rusqlite::{Connection, params_from_iter};
use serde::Serialize;

use crate::facets::{self, Facet};
use crate::fold::fold;
use crate::library::{Library, LibraryError};

/// Fields completed from the tag cache, besides those feeding a Facet and `ALBUM`:
/// fields naming people or things many Songs share. Each with the names a file may
/// hold it under (the editor shows `LABEL` as `PUBLISHER`).
pub const TAG_FIELDS: &[(&str, &[&str])] = &[
    ("ARTIST", &["ARTIST"]),
    ("ALBUMARTIST", &["ALBUMARTIST"]),
    ("GENRE", &["GENRE"]),
    ("STYLE", &["STYLE"]),
    ("COMPOSER", &["COMPOSER"]),
    ("LYRICIST", &["LYRICIST"]),
    ("CONDUCTOR", &["CONDUCTOR"]),
    ("REMIXER", &["REMIXER"]),
    ("ARRANGER", &["ARRANGER"]),
    ("PRODUCER", &["PRODUCER"]),
    ("ORIGINALARTIST", &["ORIGINALARTIST"]),
    ("PUBLISHER", &["PUBLISHER", "LABEL"]),
    ("GROUPING", &["GROUPING"]),
    ("MOOD", &["MOOD"]),
];

/// The condition of the partial index `tag_completion` (`migration_completions.sql`),
/// word for word: every name in [`TAG_FIELDS`].
const INDEXED: &str = "field IN ('ARTIST', 'ALBUMARTIST', 'GENRE', 'STYLE', 'COMPOSER', 'LYRICIST',
                'CONDUCTOR', 'REMIXER', 'ARRANGER', 'PRODUCER', 'ORIGINALARTIST',
                'PUBLISHER', 'LABEL', 'GROUPING', 'MOOD')";

/// One suggested value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Completion {
    /// As the Library spells it.
    pub value: String,
    /// How many Songs use it.
    pub songs: u32,
}

/// Where a field's values come from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Source {
    Facet(Facet),
    Albums,
    Tags(&'static [&'static str]),
}

/// A field's values, most used first.
#[derive(Debug, Default)]
struct Values {
    entries: Vec<Entry>,
}

#[derive(Debug)]
struct Entry {
    key: String,
    value: String,
    songs: u32,
}

/// The values listed so far, valid while the Library's connection has changed nothing
/// since `stamp`. Kept on the [`Library`].
#[derive(Debug, Default)]
pub(crate) struct Cache {
    stamp: u64,
    lists: HashMap<Source, Arc<Values>>,
}

/// Where `field`'s completions come from, given the fields that feed each Facet.
fn source(conn: &Connection, field: &str) -> rusqlite::Result<Option<Source>> {
    let field = field.trim().to_uppercase();
    for facet in Facet::ALL {
        if facets::facet_field_in(conn, facet)? == field {
            return Ok(Some(Source::Facet(facet)));
        }
    }
    if field == "ALBUM" {
        return Ok(Some(Source::Albums));
    }
    Ok(TAG_FIELDS
        .iter()
        .find(|(name, _)| *name == field)
        .map(|(_, names)| Source::Tags(names)))
}

/// Whether `field` has completions from somewhere other than a Facet.
pub(crate) fn completes_besides_facets(field: &str) -> bool {
    field == "ALBUM" || TAG_FIELDS.iter().any(|(name, _)| *name == field)
}

/// Whether `field` has completions (whether the editor should ask for them).
pub fn completes(library: &Library, field: &str) -> Result<bool, LibraryError> {
    Ok(source(library.conn(), field)?.is_some())
}

/// Up to `limit` values the Library has for `field` that match `typed`: those starting
/// with it first, then those with a word starting with it, each most used first. A
/// value exactly as typed isn't suggested. Nothing for a field without completions or
/// when nothing (but spaces) has been typed; asked with nothing typed, the field's
/// values are listed all the same, so the editor can have them ready before the first
/// keystroke.
pub fn completions(
    library: &Library,
    field: &str,
    typed: &str,
    limit: usize,
) -> Result<Vec<Completion>, LibraryError> {
    let wanted = fold(typed);
    let conn = library.conn();
    let Some(source) = source(conn, field)? else {
        return Ok(Vec::new());
    };
    let values = {
        let mut cache = library.completions.borrow_mut();
        let stamp = conn.total_changes();
        if cache.stamp != stamp {
            cache.lists.clear();
            cache.stamp = stamp;
        }
        match cache.lists.get(&source) {
            Some(values) => Arc::clone(values),
            None => {
                let values = Arc::new(list(conn, &source)?);
                cache.lists.insert(source, Arc::clone(&values));
                values
            }
        }
    };
    if wanted.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    Ok(values.matching(&wanted, typed.trim(), limit))
}

/// Forgets every list, e.g. when the working copy was replaced.
pub(crate) fn forget(library: &Library) {
    let mut cache = library.completions.borrow_mut();
    cache.lists.clear();
}

impl Values {
    fn matching(&self, wanted: &str, typed: &str, limit: usize) -> Vec<Completion> {
        let mut starts = Vec::new();
        let mut words = Vec::new();
        for entry in &self.entries {
            if entry.value == typed {
                continue;
            }
            if entry.key.starts_with(wanted) {
                starts.push(entry);
                if starts.len() == limit {
                    break;
                }
            } else if words.len() < limit && has_word_starting(&entry.key, wanted) {
                words.push(entry);
            }
        }
        starts
            .into_iter()
            .chain(words)
            .take(limit)
            .map(|e| Completion {
                value: e.value.clone(),
                songs: e.songs,
            })
            .collect()
    }
}

/// Whether a word of `key` other than the first starts with `wanted`: `wanted` occurs
/// right after a character that isn't a letter or a digit.
fn has_word_starting(key: &str, wanted: &str) -> bool {
    key.match_indices(wanted).any(|(at, _)| {
        key[..at]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_alphanumeric())
    })
}

/// Reads a field's values with how many Songs use each spelling, and keeps one entry
/// per folded value.
fn list(conn: &Connection, source: &Source) -> rusqlite::Result<Values> {
    // (key, spelling, Songs), possibly several spellings per key.
    let mut rows: Vec<(String, String, u32)> = Vec::new();
    match source {
        Source::Facet(facet) => {
            // Covered by the index on (facet, value_key, value).
            let mut stmt = conn.prepare_cached(
                "SELECT value_key, value, count(*) FROM song_facet
                 WHERE facet = ?1 GROUP BY value_key, value",
            )?;
            for row in
                stmt.query_map([facet.as_str()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            {
                rows.push(row?);
            }
        }
        Source::Albums => {
            // Each Album's title is already its most common spelling; the same title
            // under several Album Artists is one value.
            let mut stmt = conn.prepare_cached(
                "SELECT a.title, n.songs
                 FROM (SELECT album_key, count(*) AS songs FROM song
                       WHERE album_key IS NOT NULL GROUP BY album_key) AS n
                 JOIN album AS a ON a.key = n.album_key",
            )?;
            for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))? {
                let (title, songs) = row?;
                rows.push((fold(&title), title, songs));
            }
        }
        Source::Tags(names) => {
            // The index `tag_completion` holds these fields' rows; SQLite uses a partial
            // index only for a query repeating its condition.
            let marks = vec!["?"; names.len()].join(", ");
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT value, count(DISTINCT song_id) FROM tag INDEXED BY tag_completion
                 WHERE {INDEXED} AND field IN ({marks}) AND value <> '' GROUP BY value"
            ))?;
            for row in stmt.query_map(params_from_iter(names.iter()), |r| {
                Ok((r.get::<_, String>(0)?, r.get(1)?))
            })? {
                let (value, songs) = row?;
                rows.push((fold(&value), value, songs));
            }
        }
    }
    Ok(merge(rows))
}

/// One entry per key: the Songs of every spelling added up, named by the most used
/// spelling (ties: the smallest); most used first, then by key.
fn merge(rows: Vec<(String, String, u32)>) -> Values {
    let mut by_key: HashMap<String, (String, u32, u32)> = HashMap::new();
    for (key, value, songs) in rows {
        if key.is_empty() {
            continue;
        }
        match by_key.get_mut(&key) {
            None => {
                by_key.insert(key, (value, songs, songs));
            }
            Some((best, best_songs, total)) => {
                *total += songs;
                if songs > *best_songs || (songs == *best_songs && value < *best) {
                    *best = value;
                    *best_songs = songs;
                }
            }
        }
    }
    let mut entries: Vec<Entry> = by_key
        .into_iter()
        .map(|(key, (value, _, songs))| Entry { key, value, songs })
        .collect();
    entries.sort_unstable_by(|a, b| {
        (Reverse(a.songs), &a.key, &a.value).cmp(&(Reverse(b.songs), &b.key, &b.value))
    });
    Values { entries }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use rusqlite::params;
    use uuid::Uuid;

    use super::*;
    use crate::app_data::AppData;

    struct Fixture {
        _dir: tempfile::TempDir,
        library: Library,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let app = AppData::at(dir.path().join("app-data"));
        let music = dir.path().join("Music");
        std::fs::create_dir(&music).unwrap();
        let library = Library::create(&app, &music).unwrap();
        Fixture { _dir: dir, library }
    }

    /// Records a Song with these Tags in `conn` (one row each; a field may repeat for
    /// several native values), without deriving it.
    fn insert(conn: &Connection, tags: &[(&str, &str)]) -> Vec<u8> {
        let id = Uuid::now_v7();
        let get = |field: &str| tags.iter().find(|(f, _)| *f == field).map(|(_, v)| *v);
        conn.execute(
            "INSERT INTO song (id, root_folder_id, rel_path, tags_state, first_seen_at,
                               last_seen_at, title, album, album_artist)
             VALUES (?1, 1, ?2, 'read', 0, 0, ?3, ?4, ?5)",
            params![
                id.as_bytes(),
                format!("{id}.flac"),
                get("TITLE"),
                get("ALBUM"),
                get("ALBUMARTIST")
            ],
        )
        .unwrap();
        for (ord, (field, value)) in tags.iter().enumerate() {
            conn.execute(
                "INSERT INTO tag (song_id, field, ord, value) VALUES (?1, ?2, ?3, ?4)",
                params![id.as_bytes(), field, ord as i64, value],
            )
            .unwrap();
        }
        id.as_bytes().to_vec()
    }

    impl Fixture {
        fn add(&self, tags: &[(&str, &str)]) {
            let id = insert(self.library.conn(), tags);
            facets::derive_songs(self.library.conn(), &[id]).unwrap();
        }

        fn complete(&self, field: &str, typed: &str) -> Vec<String> {
            completions(&self.library, field, typed, 10)
                .unwrap()
                .into_iter()
                .map(|c| c.value)
                .collect()
        }
    }

    #[test]
    fn values_starting_with_the_text_come_first_then_words_each_most_used_first() {
        let f = fixture();
        for _ in 0..3 {
            f.add(&[("ARTIST", "Punkrock Kids")]);
        }
        f.add(&[("ARTIST", "Punk Ensemble")]);
        for _ in 0..5 {
            f.add(&[("ARTIST", "Daft Punk")]);
        }
        f.add(&[("ARTIST", "Spunky")]);

        assert_eq!(
            f.complete("ARTIST", "punk"),
            ["Punkrock Kids", "Punk Ensemble", "Daft Punk"],
            "a word inside another word (Spunky) doesn't match"
        );
        let counted = completions(&f.library, "ARTIST", "punk", 10).unwrap();
        assert_eq!(counted[0].songs, 3);
        assert_eq!(counted[2].songs, 5);
        assert_eq!(
            completions(&f.library, "ARTIST", "punk", 2).unwrap().len(),
            2
        );
    }

    #[test]
    fn case_and_accents_are_ignored_and_the_librarys_spelling_is_shown() {
        let f = fixture();
        f.add(&[("ARTIST", "Beyoncé")]);
        f.add(&[("ARTIST", "Beyoncé")]);
        f.add(&[("ARTIST", "beyonce")]);
        f.add(&[("ARTIST", "2LØT")]);

        assert_eq!(f.complete("ARTIST", "BEYON"), ["Beyoncé"]);
        assert_eq!(f.complete("ARTIST", "2lo"), ["2LØT"]);
        assert_eq!(
            completions(&f.library, "ARTIST", "beyonce", 10).unwrap(),
            [Completion {
                value: "Beyoncé".into(),
                songs: 3
            }],
            "every spelling's Songs count; typed in another spelling, the Library's is offered"
        );
        assert!(
            f.complete("ARTIST", "Beyoncé").is_empty(),
            "the value exactly as typed isn't suggested"
        );
    }

    #[test]
    fn facet_fields_complete_one_value_at_a_time() {
        let f = fixture();
        f.add(&[
            ("ARTIST", "Daft Punk, Pharrell Williams"),
            ("ALBUMARTIST", "Daft Punk"),
            ("GENRE", "Electronic / Disco"),
            ("STYLE", "Nu-Disco"),
        ]);

        assert_eq!(f.complete("ARTIST", "phar"), ["Pharrell Williams"]);
        assert_eq!(f.complete("albumartist", "daft"), ["Daft Punk"]);
        assert_eq!(f.complete("GENRE", "dis"), ["Disco"]);
        assert_eq!(f.complete("STYLE", "disco"), ["Nu-Disco"]);
    }

    #[test]
    fn albums_and_other_shared_fields_complete_from_the_library() {
        let f = fixture();
        f.add(&[
            ("ALBUM", "Discovery"),
            ("ALBUMARTIST", "Daft Punk"),
            ("COMPOSER", "Thomas Bangalter"),
            ("LABEL", "Virgin"),
            ("GROUPING", "Summer"),
        ]);
        f.add(&[
            ("ALBUM", "Discovery"),
            ("ALBUMARTIST", "Someone Else"),
            ("PUBLISHER", "Virgin Records"),
            ("COMPOSER", "Thomas Bangalter"),
            ("COMPOSER", "Guy-Manuel de Homem-Christo"),
        ]);

        assert_eq!(
            completions(&f.library, "ALBUM", "disc", 10).unwrap(),
            [Completion {
                value: "Discovery".into(),
                songs: 2
            }],
            "one title under several Album Artists is one value"
        );
        assert_eq!(f.complete("COMPOSER", "thom"), ["Thomas Bangalter"]);
        assert_eq!(
            f.complete("COMPOSER", "homem"),
            ["Guy-Manuel de Homem-Christo"]
        );
        assert_eq!(
            f.complete("PUBLISHER", "virgin"),
            ["Virgin", "Virgin Records"],
            "a label held as LABEL is a Label/Publisher too"
        );
        assert_eq!(f.complete("GROUPING", "sum"), ["Summer"]);
    }

    #[test]
    fn fields_without_library_values_have_none() {
        let f = fixture();
        f.add(&[("TITLE", "One More Time"), ("COMMENT", "One")]);

        assert!(f.complete("TITLE", "one").is_empty());
        assert!(f.complete("COMMENT", "one").is_empty());
        assert!(f.complete("ARTIST", "  ").is_empty());
        assert!(!completes(&f.library, "TITLE").unwrap());
        assert!(completes(&f.library, "ARTIST").unwrap());
        assert!(completes(&f.library, "COMPOSER").unwrap());
    }

    #[test]
    fn the_index_holds_every_field_completed_from_the_tag_cache() {
        // Line endings normalized: a Windows checkout has CRLF.
        let migration = include_str!("../library/migration_completions.sql").replace("\r\n", "\n");
        assert!(
            migration.contains(INDEXED),
            "the query repeats the index's condition"
        );
        for (_, names) in TAG_FIELDS {
            for name in *names {
                assert!(INDEXED.contains(&format!("'{name}'")), "{name}");
            }
        }
    }

    #[test]
    fn a_field_feeding_another_facet_completes_from_it() {
        let f = fixture();
        f.add(&[
            ("ARTISTS", "Daft Punk"),
            ("ARTIST", "Daft Punk feat. Someone"),
        ]);
        facets::set_facet_field(&f.library, Facet::Artist, "ARTISTS").unwrap();

        assert_eq!(f.complete("ARTISTS", "daft"), ["Daft Punk"]);
        assert_eq!(
            f.complete("ARTIST", "daft"),
            ["Daft Punk feat. Someone"],
            "no longer a Facet field: from the tag cache"
        );
    }

    #[test]
    fn the_list_is_read_again_after_the_library_changes() {
        let f = fixture();
        f.add(&[("ARTIST", "Daft Punk")]);
        assert_eq!(f.complete("ARTIST", "da"), ["Daft Punk"]);

        f.add(&[("ARTIST", "Dancer")]);
        f.add(&[("ARTIST", "Dancer")]);
        assert_eq!(f.complete("ARTIST", "da"), ["Dancer", "Daft Punk"]);
    }

    /// The acceptance benchmark: a 100k-Song Library, every keystroke well under 50 ms,
    /// including the first one after a change (which lists the field again).
    /// Run with `cargo test -p opentransorma-core --release -- --ignored --nocapture
    /// completions`.
    #[test]
    #[ignore = "builds a 100k-Song Library; run by hand to measure"]
    fn completes_100k_songs_within_a_keystroke() {
        const SONGS: usize = 100_000;
        const SYLLABLES: [&str; 16] = [
            "ka", "ri", "mo", "lu", "tra", "zen", "bé", "ø", "na", "so", "vi", "pe", "dor", "al",
            "qu", "is",
        ];
        let f = fixture();
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize
        };
        let mut name = |words: usize| -> String {
            (0..words)
                .map(|_| {
                    let w: String = (0..3).map(|_| SYLLABLES[next() % 16]).collect();
                    let mut chars = w.chars();
                    let first = chars.next().unwrap().to_uppercase();
                    first.chain(chars).collect::<String>()
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        let artists: Vec<String> = (0..20_000).map(|_| name(2)).collect();
        let albums: Vec<String> = (0..10_000).map(|_| name(2)).collect();
        let composers: Vec<String> = (0..5_000).map(|_| name(2)).collect();
        let styles: Vec<String> = (0..500).map(|_| name(1)).collect();
        let started = Instant::now();
        let conn = f.library.conn();
        let tx = conn.unchecked_transaction().unwrap();
        let mut ids = Vec::with_capacity(SONGS);
        for n in 0..SONGS {
            let r = next();
            let artist = format!(
                "{}, {}",
                artists[r % artists.len()],
                artists[(r >> 20) % artists.len()]
            );
            let title = format!("Title {n}");
            let id = insert(
                &tx,
                &[
                    ("TITLE", &title),
                    ("ARTIST", &artist),
                    ("ALBUMARTIST", &artists[n / 10 % artists.len()]),
                    ("ALBUM", &albums[n / 10 % albums.len()]),
                    ("GENRE", "Electronic / Disco"),
                    ("STYLE", &styles[(r >> 8) % styles.len()]),
                    ("COMPOSER", &composers[(r >> 12) % composers.len()]),
                    ("DATE", "2001"),
                    ("TRACKNUMBER", "3"),
                    ("COMMENT", "Some comment"),
                    ("BPM", "120"),
                    ("INITIALKEY", "8A"),
                    ("PUBLISHER", "Virgin"),
                    ("ISRC", "GBAAA0000001"),
                ],
            );
            ids.push(id);
        }
        for batch in ids.chunks(1000) {
            facets::derive_songs(&tx, batch).unwrap();
        }
        tx.commit().unwrap();
        println!("built in {:.2?}", started.elapsed());

        let mut worst = (Duration::ZERO, String::new());
        for field in ["ARTIST", "ALBUMARTIST", "ALBUM", "STYLE", "COMPOSER"] {
            for query in ["k", "kar", "karimo", "mo", "bé", "zenlu", "qqq"] {
                // The first keystroke after a change lists the field again.
                conn.execute("UPDATE song SET year = year WHERE rowid = 1", [])
                    .unwrap();
                for end in query.char_indices().map(|(i, c)| i + c.len_utf8()) {
                    let typed = &query[..end];
                    let start = Instant::now();
                    let found = completions(&f.library, field, typed, 8).unwrap();
                    let took = start.elapsed();
                    std::hint::black_box(found);
                    if took > worst.0 {
                        worst = (took, format!("{field} {typed:?}"));
                    }
                }
            }
            conn.execute("UPDATE song SET year = year WHERE rowid = 1", [])
                .unwrap();
            let start = Instant::now();
            completions(&f.library, field, "ka", 8).unwrap();
            let listing = start.elapsed();
            let start = Instant::now();
            completions(&f.library, field, "kar", 8).unwrap();
            println!(
                "{field}: first keystroke after a change {listing:.2?}, then {:.2?}",
                start.elapsed()
            );
        }
        println!("slowest keystroke: {} {:.2?}", worst.1, worst.0);
        assert!(worst.0 < Duration::from_millis(50), "{worst:?}");
    }
}
