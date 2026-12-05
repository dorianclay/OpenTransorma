use std::time::{Duration, Instant};

use rusqlite::{Connection, params};
use uuid::Uuid;

use super::*;
use crate::app_data::AppData;
use crate::facets::{self, Facet};

struct Fixture {
    dir: tempfile::TempDir,
    library: Library,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let app = AppData::at(dir.path().join("app-data"));
    let music = dir.path().join("Music");
    std::fs::create_dir(&music).unwrap();
    let library = Library::create(&app, &music).unwrap();
    Fixture { library, dir }
}

/// Records a Song with these Tags (one value each) in `conn`, without deriving it.
fn insert(conn: &Connection, rel_path: &str, tags: &[(&str, &str)]) -> SongId {
    let id = Uuid::now_v7();
    let get = |field: &str| tags.iter().find(|(f, _)| *f == field).map(|(_, v)| *v);
    conn.execute(
        "INSERT INTO song (id, root_folder_id, rel_path, tags_state, first_seen_at,
                           last_seen_at, title, album, album_artist)
         VALUES (?1, 1, ?2, 'read', 0, 0, ?3, ?4, ?5)",
        params![
            id.as_bytes(),
            rel_path,
            get("TITLE"),
            get("ALBUM"),
            get("ALBUMARTIST")
        ],
    )
    .unwrap();
    for (field, value) in tags {
        conn.execute(
            "INSERT INTO tag (song_id, field, ord, value) VALUES (?1, ?2, 0, ?3)",
            params![id.as_bytes(), field, value],
        )
        .unwrap();
    }
    SongId(id)
}

impl Fixture {
    fn conn(&self) -> &Connection {
        self.library.conn()
    }

    /// Records a Song and derives it, as the tag readers do.
    fn add(&self, tags: &[(&str, &str)]) -> SongId {
        self.add_at(&format!("{}.flac", Uuid::now_v7()), tags)
    }

    fn add_at(&self, rel_path: &str, tags: &[(&str, &str)]) -> SongId {
        let id = insert(self.conn(), rel_path, tags);
        facets::derive_songs(self.conn(), &[id.0.as_bytes().to_vec()]).unwrap();
        id
    }

    fn find(&self, query: &str) -> Vec<SongId> {
        search(&self.library, query, 100).unwrap().songs
    }

    fn suggestion(&self, query: &str) -> Option<String> {
        search(&self.library, query, 100).unwrap().suggestion
    }
}

#[test]
fn letters_without_a_decomposition_are_folded() {
    let f = fixture();
    let lot = f.add(&[("TITLE", "Ultraviolet"), ("ARTIST", "2LØT")]);
    let journee = f.add(&[("TITLE", "Journée"), ("ARTIST", "Someone")]);
    let strasse = f.add(&[("TITLE", "Straße"), ("ARTIST", "Kraftwerk")]);

    assert_eq!(f.find("2lot"), [lot]);
    assert_eq!(f.find("2LØT"), [lot]);
    assert_eq!(f.find("journee"), [journee]);
    assert_eq!(f.find("JOURNÉE"), [journee]);
    assert_eq!(f.find("strasse"), [strasse]);
    assert_eq!(f.find("Straße"), [strasse]);
}

#[test]
fn every_word_is_a_prefix_and_all_must_match() {
    let f = fixture();
    let karimo = f.add(&[("TITLE", "Karimo Monday"), ("ARTIST", "Somebody")]);
    let _other = f.add(&[("TITLE", "Karimo Tuesday"), ("ARTIST", "Somebody")]);

    assert_eq!(f.find("k").len(), 2);
    assert_eq!(f.find("kar mon"), [karimo]);
    assert_eq!(f.find("mon kar"), [karimo]);
    assert_eq!(f.find("kar somebody mo").len(), 1);
    assert!(f.find("kar wednesday").is_empty());
}

#[test]
fn every_field_is_searched_but_not_the_path() {
    let f = fixture();
    let song = f.add_at(
        "Pathonly/Folder/file.flac",
        &[
            ("TITLE", "Title words"),
            ("ARTIST", "Artist Name"),
            ("ALBUMARTIST", "Album Artist Person"),
            ("ALBUM", "Album Words"),
            ("GENRE", "Electronic"),
            ("STYLE", "Downtempo"),
        ],
    );
    for query in [
        "title",
        "artist",
        "person",
        "album",
        "electronic",
        "downtempo",
    ] {
        assert_eq!(f.find(query), [song], "{query}");
    }
    assert!(f.find("pathonly").is_empty());
    assert!(f.find("folder").is_empty());
    assert!(f.find("flac").is_empty());
}

#[test]
fn every_multi_value_facet_is_searched() {
    let f = fixture();
    let song = f.add(&[
        ("TITLE", "Song"),
        ("ARTIST", "First Person, Second Person"),
        ("GENRE", "House / Techno"),
    ]);
    assert_eq!(f.find("second"), [song]);
    assert_eq!(f.find("techno"), [song]);
}

#[test]
fn title_outranks_artist_outranks_album_outranks_genre() {
    let f = fixture();
    let genre = f.add(&[("TITLE", "One"), ("GENRE", "Velvet")]);
    let album = f.add(&[("TITLE", "Two"), ("ALBUM", "Velvet")]);
    let title = f.add(&[("TITLE", "Velvet")]);
    let artist = f.add(&[("TITLE", "Three"), ("ARTIST", "Velvet")]);
    let style = f.add(&[("TITLE", "Four"), ("STYLE", "Velvet")]);

    let found = f.find("velvet");
    assert_eq!(found[..3], [title, artist, album]);
    assert_eq!(found.len(), 5);
    assert!(found[3..].contains(&genre) && found[3..].contains(&style));
}

#[test]
fn a_limit_says_whether_there_is_more() {
    let f = fixture();
    for n in 0..5 {
        f.add(&[("TITLE", &format!("Song {n}"))]);
    }
    let some = search(&f.library, "song", 3).unwrap();
    assert_eq!(some.songs.len(), 3);
    assert!(some.more);
    let all = search(&f.library, "song", 5).unwrap();
    assert_eq!(all.songs.len(), 5);
    assert!(!all.more);
    assert!(search(&f.library, "song", 0).unwrap().songs.is_empty());
}

#[test]
fn query_syntax_is_just_text() {
    let f = fixture();
    let song = f.add(&[("TITLE", "AND OR NOT"), ("ARTIST", "AC/DC")]);
    for query in [
        "\"", "*", "-", "(", "AND", "NOT", "title:x", "^", "ac/dc", "ac-dc", "\"and\"", "", "   ",
        "★",
    ] {
        search(&f.library, query, 10).unwrap();
    }
    assert_eq!(f.find("and or not"), [song]);
    assert_eq!(f.find("ac/dc"), [song]);
    assert_eq!(f.find("ac dc"), [song]);
    assert!(f.find("").is_empty());
}

#[test]
fn apostrophes_do_not_split_words() {
    let f = fixture();
    let song = f.add(&[("TITLE", "Don’t Stop Me Now"), ("ARTIST", "Queen")]);
    assert_eq!(f.find("dont"), [song]);
    assert_eq!(f.find("don't"), [song]);
    assert_eq!(f.find("don’t stop"), [song]);
}

#[test]
fn a_misspelt_query_with_no_results_offers_a_suggestion() {
    let f = fixture();
    f.add(&[("TITLE", "Journée"), ("ARTIST", "Beyoncé")]);
    f.add(&[("TITLE", "Halo"), ("ARTIST", "Beyoncé")]);

    let missed = search(&f.library, "jornee", 10).unwrap();
    assert!(missed.songs.is_empty());
    assert_eq!(missed.suggestion.as_deref(), Some("Journée"));
    // Still typing.
    assert_eq!(f.suggestion("jorn").as_deref(), Some("Journée"));
    // The first two letters swapped, or an extra first letter.
    assert_eq!(f.suggestion("ojurnee").as_deref(), Some("Journée"));
    assert_eq!(f.suggestion("hjournee").as_deref(), Some("Journée"));
    // A swap; and only the misspelt word changes: the others stay as typed.
    assert_eq!(
        f.suggestion("beyocne HALO").as_deref(),
        Some("Beyoncé HALO")
    );
    // The suggestion itself finds something.
    assert!(!f.find("beyonce halo").is_empty());
}

#[test]
fn a_suggestion_is_spelt_the_way_the_library_spells_it_most() {
    let f = fixture();
    f.add(&[("TITLE", "Journée"), ("ARTIST", "Sigur Rós")]);
    f.add(&[("TITLE", "Une journée"), ("ALBUM", "La Journée")]);
    f.add(&[("TITLE", "JOURNEE"), ("ARTIST", "Somebody")]);
    // Inside a longer value, after punctuation, and in Artists.
    f.add(&[
        ("TITLE", "Hopelandic (Live)"),
        ("ARTIST", "Sigur Rós, AC/DC"),
    ]);

    // "Journée" three times, "journée" and "JOURNEE" once each.
    assert_eq!(f.suggestion("jornee").as_deref(), Some("Journée"));
    assert_eq!(f.suggestion("sigur rso").as_deref(), Some("sigur Rós"));
    assert_eq!(f.suggestion("hopelndic").as_deref(), Some("Hopelandic"));
    assert_eq!(f.suggestion("sigur ac dcc").as_deref(), Some("sigur ac DC"));
}

#[test]
fn artists_and_albums_match_every_word_by_prefix() {
    let f = fixture();
    f.add(&[
        ("TITLE", "Halo"),
        ("ARTIST", "Beyoncé"),
        ("ALBUM", "I Am... Sasha Fierce"),
    ]);
    f.add(&[
        ("TITLE", "Drunk in Love"),
        ("ARTIST", "Beyoncé & Jay-Z"),
        ("ALBUMARTIST", "Beyoncé"),
        ("ALBUM", "Beyoncé"),
    ]);
    f.add(&[
        ("TITLE", "One More Time"),
        ("ARTIST", "Daft Punk"),
        ("ALBUM", "Discovery"),
    ]);
    f.add(&[
        ("TITLE", "Punk Song"),
        ("ARTIST", "Somebody"),
        ("ALBUM", "Daft Punk Covers"),
    ]);
    let artists = |q: &str| -> Vec<String> {
        artists(&f.library, q, 10)
            .unwrap()
            .items
            .into_iter()
            .map(|a| a.name)
            .collect()
    };
    let album_names = |q: &str| -> Vec<String> {
        albums(&f.library, q, 10)
            .unwrap()
            .items
            .into_iter()
            .map(|a| format!("{} / {}", a.title, a.album_artist))
            .collect()
    };

    assert_eq!(artists("beyon"), ["Beyoncé"]);
    assert_eq!(artists("BEYONCE"), ["Beyoncé"]);
    assert_eq!(artists("jay"), ["Jay-Z"]);
    assert_eq!(artists("punk daft"), ["Daft Punk"]);
    assert_eq!(artists("punk"), ["Daft Punk"]);
    assert!(artists("halo").is_empty(), "a Song title isn't an Artist");
    assert!(artists("").is_empty());

    // A title starting with the query first, then a title matching every word, then
    // an Album found through its Album Artist.
    assert_eq!(
        album_names("daft punk"),
        ["Daft Punk Covers / Somebody", "Discovery / Daft Punk"]
    );
    assert_eq!(
        album_names("punk"),
        ["Daft Punk Covers / Somebody", "Discovery / Daft Punk"]
    );
    assert_eq!(album_names("sasha"), ["I Am... Sasha Fierce / Beyoncé"]);
    assert_eq!(
        album_names("beyonce"),
        ["Beyoncé / Beyoncé", "I Am... Sasha Fierce / Beyoncé"]
    );

    let one = albums(&f.library, "punk", 1).unwrap();
    assert_eq!(one.items.len(), 1);
    assert!(one.more);
    assert!(!albums(&f.library, "punk", 2).unwrap().more);
}

#[test]
fn no_suggestion_without_a_close_word_or_when_something_matched() {
    let f = fixture();
    f.add(&[("TITLE", "Journée"), ("ARTIST", "Somebody")]);
    f.add(&[("TITLE", "Other"), ("ARTIST", "Nobody")]);

    assert_eq!(f.suggestion("journee"), None, "found something");
    assert_eq!(f.suggestion("xylophone"), None, "nothing close");
    assert_eq!(f.suggestion("jx"), None, "too short to respell");
    // Every word is known, they're just never together: respelling can't help.
    assert_eq!(f.suggestion("journee nobody"), None);
    // The respelt words would never be found together either.
    assert_eq!(f.suggestion("jornee nobdy"), None);
}

#[test]
fn the_index_follows_tag_changes() {
    let f = fixture();
    let song = f.add(&[("TITLE", "Before"), ("ARTIST", "Old Artist")]);
    assert_eq!(f.find("before"), [song]);

    let id = song.0.as_bytes().to_vec();
    f.conn()
        .execute(
            "UPDATE song SET title = 'After' WHERE id = ?1",
            [id.as_slice()],
        )
        .unwrap();
    f.conn()
        .execute(
            "UPDATE tag SET value = 'New Artist' WHERE song_id = ?1 AND field = 'ARTIST'",
            [id.as_slice()],
        )
        .unwrap();
    facets::derive_songs(f.conn(), std::slice::from_ref(&id)).unwrap();

    assert!(f.find("before").is_empty());
    assert!(f.find("old").is_empty());
    assert_eq!(f.find("after"), [song]);
    assert_eq!(f.find("new artist"), [song]);
    let docs: i64 = f
        .conn()
        .query_row("SELECT count(*) FROM search_doc", [], |r| r.get(0))
        .unwrap();
    assert_eq!(docs, 1);
    // The vocabulary forgets the old words too, so they are never suggested.
    assert_eq!(f.suggestion("befor"), None);
}

#[test]
fn a_song_whose_tags_are_gone_leaves_the_index() {
    let f = fixture();
    let song = f.add(&[("TITLE", "Vanishing")]);
    let id = song.0.as_bytes().to_vec();
    f.conn()
        .execute(
            "UPDATE song SET title = NULL WHERE id = ?1",
            [id.as_slice()],
        )
        .unwrap();
    f.conn()
        .execute("DELETE FROM tag WHERE song_id = ?1", [id.as_slice()])
        .unwrap();
    facets::derive_songs(f.conn(), &[id]).unwrap();
    assert!(f.find("vanishing").is_empty());
    let docs: i64 = f
        .conn()
        .query_row("SELECT count(*) FROM search_doc", [], |r| r.get(0))
        .unwrap();
    assert_eq!(docs, 0);
}

#[test]
fn a_deleted_song_leaves_the_index() {
    let f = fixture();
    let gone = f.add(&[("TITLE", "Ephemeral")]);
    let kept = f.add(&[("TITLE", "Ephemeral Too")]);
    f.conn()
        .execute("DELETE FROM song WHERE id = ?1", [gone.0.as_bytes()])
        .unwrap();
    assert_eq!(f.find("ephemeral"), [kept]);
    let docs: i64 = f
        .conn()
        .query_row("SELECT count(*) FROM search_doc", [], |r| r.get(0))
        .unwrap();
    assert_eq!(docs, 1);
}

#[test]
fn rederiving_every_song_rebuilds_the_index() {
    let f = fixture();
    let song = f.add(&[
        ("TITLE", "Song"),
        ("ARTIST", "Credited"),
        ("COMPOSER", "Writer"),
    ]);
    assert!(f.find("writer").is_empty());

    facets::set_facet_field(&f.library, Facet::Artist, "COMPOSER").unwrap();
    assert_eq!(f.find("writer"), [song]);
    assert!(f.find("credited").is_empty());

    // Rebuilding by hand gives the same.
    rebuild_index(&f.library).unwrap();
    assert_eq!(f.find("writer"), [song]);
}

#[test]
fn the_index_survives_publishing_a_snapshot() {
    // `VACUUM` may renumber `song`'s implicit rowids; the index must not depend on them.
    let f = fixture();
    let mut ids = Vec::new();
    for n in 0..20 {
        ids.push(f.add(&[("TITLE", &format!("Track {n}")), ("ARTIST", "Same")]));
    }
    for gone in &ids[..10] {
        f.conn()
            .execute("DELETE FROM song WHERE id = ?1", [gone.0.as_bytes()])
            .unwrap();
    }
    let copy = f.dir.path().join("copy.db");
    f.conn()
        .execute("VACUUM INTO ?1", [copy.to_str().unwrap()])
        .unwrap();
    let conn = Connection::open(&copy).unwrap();
    for (n, id) in ids.iter().enumerate().skip(10) {
        let found = search_in(&conn, &format!("track {n}"), 10).unwrap().songs;
        assert_eq!(found, [*id], "track {n}");
    }
    // Fails if the index and its documents disagree.
    conn.execute(
        "INSERT INTO song_search (song_search) VALUES ('integrity-check')",
        [],
    )
    .unwrap();
}

#[test]
fn search_text_is_the_shared_fold_without_apostrophes() {
    assert_eq!(search_text("2LØT"), "2lot");
    assert_eq!(search_text("Journée"), "journee");
    assert_eq!(search_text("Sæglópur"), "saeglopur");
    assert_eq!(search_text("Don't"), "dont");
    assert_eq!(search_text("Rock ’n’ Roll"), "rock n roll");
}

// ---------------------------------------------------------------------------------------
// Timing

/// Syllables for synthetic words: 40³ = 64,000 three-syllable words, so the vocabulary
/// is the size of a real large Library's.
const SYLLABLES: [&str; 40] = [
    "ka", "ri", "mo", "lu", "ne", "sa", "to", "vi", "de", "ra", "po", "li", "ma", "zu", "fe", "go",
    "hi", "ja", "ko", "be", "ny", "qu", "we", "xo", "ul", "an", "el", "is", "or", "um", "bra",
    "cle", "dro", "fla", "gri", "plo", "stu", "tra", "vel", "zen",
];
const SPICE: [&str; 10] = [
    "Journée",
    "2LØT",
    "Beyoncé",
    "Sigur Rós",
    "Mötley Crüe",
    "坂本龍一",
    "Ólafur Arnalds",
    "Café Tacvba",
    "Røyksopp",
    "Don’t",
];

/// A tiny deterministic generator (xorshift), so runs compare.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as usize
    }

    fn word(&mut self) -> String {
        if self.next().is_multiple_of(20) {
            return SPICE[self.next() % SPICE.len()].to_owned();
        }
        let mut w: String = (0..3).map(|_| SYLLABLES[self.next() % 40]).collect();
        w[..1].make_ascii_uppercase();
        w
    }

    fn words(&mut self, n: usize) -> String {
        (0..n).map(|_| self.word()).collect::<Vec<_>>().join(" ")
    }
}

fn time<T>(what: &str, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = f();
    println!("{what}: {:.2?}", start.elapsed());
    out
}

/// Types each query one letter at a time, searching after every keystroke as the Search
/// UI does (Songs, Artists and Albums; best of 3, to see past other processes), and
/// returns the slowest keystroke.
fn slowest_keystroke(library: &Library) -> (Duration, String) {
    const QUERIES: [&str; 10] = [
        "journee",
        "2lot",
        "beyonce halo",
        "ka ri",
        "b",
        "kamolu tra",
        "zzq",
        "jornee",
        "beyonse",
        "kamolo tri",
    ];
    let mut worst = (Duration::ZERO, String::new());
    for query in QUERIES {
        for end in query.char_indices().map(|(i, c)| i + c.len_utf8()) {
            let typed = &query[..end];
            let took = (0..3)
                .map(|_| {
                    let start = Instant::now();
                    search(library, typed, 200).unwrap();
                    artists(library, typed, 24).unwrap();
                    albums(library, typed, 24).unwrap();
                    start.elapsed()
                })
                .min()
                .unwrap();
            if took > worst.0 {
                worst = (took, typed.to_owned());
            }
        }
    }
    println!("  slowest keystroke: {:?} {:.2?}", worst.1, worst.0);
    worst
}

/// The acceptance benchmark: a 100k-Song Library, every keystroke under 50 ms.
/// Run with `cargo test -p opentransorma-core --release -- --ignored --nocapture search`.
#[test]
#[ignore = "builds a 100k-Song Library; run by hand to measure"]
fn searches_100k_songs_within_a_keystroke() {
    const SONGS: usize = 100_000;
    let f = fixture();
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let artists: Vec<String> = (0..8_000).map(|_| rng.words(2)).collect();
    let albums: Vec<String> = (0..10_000).map(|_| rng.words(2)).collect();
    let genres = [
        "Electronic",
        "Rock",
        "Jazz",
        "Hip Hop",
        "Classical",
        "Folk, World, & Country",
        "Pop",
        "Funk / Soul",
    ];
    let tx = f.conn().unchecked_transaction().unwrap();
    let mut ids = Vec::with_capacity(SONGS);
    for n in 0..SONGS {
        let artist = &artists[rng.next() % artists.len()];
        let featured = &artists[rng.next() % artists.len()];
        let album = &albums[n / 10 % albums.len()];
        let length = 1 + rng.next() % 4;
        let title = rng.words(length);
        let genre = genres[rng.next() % genres.len()];
        let style = rng.words(1);
        let id = insert(
            &tx,
            &format!("Music/{artist}/{album}/{n:06} {title}.flac"),
            &[
                ("TITLE", &title),
                ("ARTIST", &format!("{artist}, {featured}")),
                ("ALBUMARTIST", artist),
                ("ALBUM", album),
                ("GENRE", genre),
                ("STYLE", &style),
            ],
        );
        ids.push(id.0.as_bytes().to_vec());
    }
    tx.commit().unwrap();

    // As the tag readers record a first scan: batches of 200, one transaction each.
    let derive = |ids: &[Vec<u8>]| {
        for batch in ids.chunks(200) {
            let tx = f.conn().unchecked_transaction().unwrap();
            facets::derive_songs(&tx, batch).unwrap();
            tx.commit().unwrap();
        }
    };
    time(
        "first scan: derive and index 100k Songs in batches of 200",
        || derive(&ids),
    );
    let vocab: i64 = f
        .conn()
        .query_row("SELECT count(*) FROM song_search_vocab", [], |r| r.get(0))
        .unwrap();
    println!("vocabulary: {vocab} terms");
    let mut worst = vec![slowest_keystroke(&f.library)];

    // Tags changing afterwards: every 10th Song re-read, leaving deleted documents
    // behind in the index.
    let changed: Vec<Vec<u8>> = ids.iter().step_by(10).cloned().collect();
    time("re-derive and re-index 10k Songs in batches of 200", || {
        derive(&changed)
    });
    worst.push(slowest_keystroke(&f.library));

    time(
        "search index alone: re-index 100k Songs in batches of 200",
        || {
            for batch in ids.chunks(200) {
                let tx = f.conn().unchecked_transaction().unwrap();
                index_songs(&tx, batch).unwrap();
                tx.commit().unwrap();
            }
        },
    );
    worst.push(slowest_keystroke(&f.library));

    time("rebuild the whole index", || {
        rebuild_index(&f.library).unwrap()
    });
    worst.push(slowest_keystroke(&f.library));

    assert!(!search(&f.library, "2lot", 10).unwrap().songs.is_empty());
    let missed = search(&f.library, "jornee", 10).unwrap();
    assert_eq!(missed.suggestion.as_deref(), Some("Journée"));
    for (took, typed) in worst {
        assert!(took < Duration::from_millis(50), "{typed:?} took {took:?}");
    }
}
