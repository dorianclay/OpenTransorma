use std::path::PathBuf;
use std::time::Instant;

use uuid::Uuid;

use super::*;
use crate::app_data::AppData;
use crate::library::migrations::migrate;

struct Fixture {
    _dir: tempfile::TempDir,
    music: PathBuf,
    library: Library,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let app = AppData::at(dir.path().join("app-data"));
    let music = dir.path().join("Music");
    std::fs::create_dir(&music).unwrap();
    let library = Library::create(&app, &music).unwrap();
    Fixture {
        music: library.root_folder().to_owned(),
        library,
        _dir: dir,
    }
}

/// A Song as the tag readers record it: `song` columns plus `tag` rows. A field given
/// several values holds them natively.
struct Song {
    tags: Vec<(String, Vec<String>)>,
    compilation: bool,
}

fn song(tags: &[(&str, &[&str])]) -> Song {
    Song {
        tags: tags
            .iter()
            .map(|(f, v)| (f.to_string(), v.iter().map(|v| v.to_string()).collect()))
            .collect(),
        compilation: false,
    }
}

fn artist(value: &str) -> Song {
    song(&[("ARTIST", &[value])])
}

impl Fixture {
    fn conn(&self) -> &Connection {
        self.library.conn()
    }

    /// Records a Song without deriving anything.
    fn insert(&self, song: Song) -> SongId {
        let id = Uuid::now_v7();
        let first = |field: &str| {
            song.tags
                .iter()
                .find(|(f, _)| f == field)
                .and_then(|(_, v)| v.first())
                .cloned()
        };
        self.conn()
            .execute(
                "INSERT INTO song (id, root_folder_id, rel_path, tags_state, first_seen_at,
                                   last_seen_at, title, album, album_artist, is_compilation)
                 VALUES (?1, 1, ?2, 'read', 0, 0, ?3, ?4, ?5, ?6)",
                params![
                    id.as_bytes(),
                    format!("{id}.flac"),
                    first("TITLE"),
                    first("ALBUM"),
                    first("ALBUMARTIST"),
                    song.compilation
                ],
            )
            .unwrap();
        for (field, values) in &song.tags {
            for (ord, value) in values.iter().enumerate() {
                self.conn()
                    .execute(
                        "INSERT INTO tag (song_id, field, ord, value, native_multi)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![id.as_bytes(), field, ord as i64, value, values.len() > 1],
                    )
                    .unwrap();
            }
        }
        SongId(id)
    }

    /// Records a Song and derives it, as the tag readers do.
    fn add(&self, song: Song) -> SongId {
        let id = self.insert(song);
        derive_songs(self.conn(), &[id.0.as_bytes().to_vec()]).unwrap();
        id
    }

    fn facet(&self, song: SongId, facet: Facet) -> Vec<String> {
        self.conn()
            .prepare("SELECT value FROM song_facet WHERE song_id = ?1 AND facet = ?2 ORDER BY ord")
            .unwrap()
            .query_map(params![song.0.as_bytes(), facet.as_str()], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn album_key_of(&self, song: SongId) -> Option<String> {
        self.conn()
            .query_row(
                "SELECT album_key FROM song WHERE id = ?1",
                [song.0.as_bytes()],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn albums(&self) -> Vec<(String, String, bool)> {
        self.conn()
            .prepare("SELECT title, album_artist, is_compilation FROM album ORDER BY key")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn names(&self, table: &str) -> Vec<String> {
        self.conn()
            .prepare(&format!("SELECT name FROM {table} ORDER BY key"))
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }
}

#[test]
fn a_new_library_has_the_default_separators() {
    let f = fixture();
    for (field, expected) in DEFAULT_SEPARATORS {
        assert_eq!(separators(&f.library, field).unwrap(), *expected, "{field}");
    }
    // Any other field splits on `\\` only.
    assert_eq!(
        separators(&f.library, "composer").unwrap(),
        [FALLBACK_SEPARATOR]
    );

    // The migration seeds exactly DEFAULT_SEPARATORS.
    let mut conn = Connection::open_in_memory().unwrap();
    migrate(&mut conn).unwrap();
    let seeded: i64 = conn
        .query_row("SELECT count(*) FROM separator_default", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        seeded,
        DEFAULT_SEPARATORS
            .iter()
            .map(|(_, s)| s.len() as i64)
            .sum::<i64>()
    );
}

#[test]
fn the_longest_separator_wins_kettama_shady_nasty_fred_again() {
    let f = fixture();
    set_separators(&f.library, "ARTIST", &[", ", ", & "]).unwrap();

    let song = f.add(artist("KETTAMA, Shady Nasty, & Fred again.."));

    assert_eq!(
        f.facet(song, Facet::Artist),
        ["KETTAMA", "Shady Nasty", "Fred again.."]
    );
    assert_eq!(
        f.names("artist"),
        ["Fred again..", "KETTAMA", "Shady Nasty"]
    );
}

#[test]
fn tyler_the_creator_stays_whole_once_excepted() {
    let f = fixture();
    let song = f.add(artist("Tyler, The Creator"));
    let other = f.add(artist("Tyler, The Creator & Kali Uchis"));
    assert_eq!(f.facet(song, Facet::Artist), ["Tyler", "The Creator"]);

    assert!(add_split_exception(&f.library, "ARTIST", "Tyler, The Creator").unwrap());
    assert!(!add_split_exception(&f.library, "ARTIST", "tyler, the creator").unwrap());

    assert_eq!(f.facet(song, Facet::Artist), ["Tyler, The Creator"]);
    assert_eq!(
        f.facet(other, Facet::Artist),
        ["Tyler, The Creator", "Kali Uchis"]
    );
    assert_eq!(f.names("artist"), ["Kali Uchis", "Tyler, The Creator"]);
    // Songs read later are split with the exception too.
    let later = f.add(artist("Tyler, The Creator"));
    assert_eq!(f.facet(later, Facet::Artist), ["Tyler, The Creator"]);

    assert!(remove_split_exception(&f.library, "TYLER, THE CREATOR").unwrap());
    assert!(split_exceptions(&f.library).unwrap().is_empty());
    assert_eq!(f.facet(song, Facet::Artist), ["Tyler", "The Creator"]);
}

#[test]
fn album_of_the_year_is_one_album_whatever_its_case() {
    let f = fixture();
    let a = f.add(song(&[
        ("ARTIST", &["Someone"]),
        ("ALBUM", &["album of the year"]),
    ]));
    let b = f.add(song(&[
        ("ARTIST", &["someone"]),
        ("ALBUM", &["Album of the Year"]),
    ]));
    let c = f.add(song(&[
        ("ARTIST", &["Someone"]),
        ("ALBUM", &["Album of the Year"]),
    ]));

    assert!(f.album_key_of(a).is_some());
    assert_eq!(f.album_key_of(a), f.album_key_of(b));
    assert_eq!(f.album_key_of(b), f.album_key_of(c));
    // Named by the spelling most Songs use.
    assert_eq!(
        f.albums(),
        [("Album of the Year".into(), "Someone".into(), false)]
    );
    assert_eq!(f.names("artist"), ["Someone"]);
}

#[test]
fn albums_are_by_album_artist_falling_back_to_the_first_artist() {
    let f = fixture();
    let tagged = f.add(song(&[
        ("ARTIST", &["Fred again.., Brian Eno"]),
        ("ALBUMARTIST", &["Fred again.."]),
        ("ALBUM", &["Secret Life"]),
    ]));
    let untagged = f.add(song(&[
        ("ARTIST", &["Fred again.."]),
        ("ALBUM", &["Secret Life"]),
    ]));
    let other = f.add(song(&[
        ("ARTIST", &["Brian Eno"]),
        ("ALBUM", &["Secret Life"]),
    ]));

    assert_eq!(
        f.album_key_of(tagged),
        Some(album_key("fred again..", "secret life"))
    );
    assert_eq!(f.album_key_of(tagged), f.album_key_of(untagged));
    assert_ne!(f.album_key_of(tagged), f.album_key_of(other));
    assert_eq!(f.facet(tagged, Facet::AlbumArtist), ["Fred again.."]);
    // The fallback is only for the Album, not the Album Artist Facet.
    assert!(f.facet(untagged, Facet::AlbumArtist).is_empty());
}

#[test]
fn compilations_are_by_various_artists() {
    let f = fixture();
    let a = f.add(Song {
        compilation: true,
        ..song(&[
            ("ARTIST", &["KETTAMA"]),
            ("ALBUMARTIST", &["Some DJ"]),
            ("ALBUM", &["Club Mix"]),
        ])
    });
    let b = f.add(Song {
        compilation: true,
        ..song(&[("ARTIST", &["Fred again.."]), ("ALBUM", &["Club Mix"])])
    });

    assert_eq!(
        f.album_key_of(a),
        Some(album_key(VARIOUS_ARTISTS, "Club Mix"))
    );
    assert_eq!(f.album_key_of(a), f.album_key_of(b));
    assert_eq!(
        f.albums(),
        [("Club Mix".into(), VARIOUS_ARTISTS.into(), true)]
    );
}

#[test]
fn songs_without_an_album_are_their_artists_loose_tracks() {
    let f = fixture();
    let single = f.add(song(&[
        ("ARTIST", &["KETTAMA, Fred again.."]),
        ("TITLE", &["Single"]),
    ]));
    let on_album = f.add(song(&[("ARTIST", &["KETTAMA"]), ("ALBUM", &["Ascend"])]));

    assert_eq!(f.album_key_of(single), None);
    assert!(f.album_key_of(on_album).is_some());
    assert_eq!(
        loose_tracks(&f.library, &fold("kettama")).unwrap(),
        [single]
    );
    assert_eq!(
        loose_tracks(&f.library, &fold("FRED AGAIN..")).unwrap(),
        [single]
    );
    assert_eq!(f.albums().len(), 1);
}

#[test]
fn native_multi_values_are_never_split() {
    let f = fixture();
    let song = f.add(song(&[
        ("ARTIST", &["Tyler, The Creator", "Kali Uchis"]),
        ("GENRE", &["Hip Hop / Rap", "R&B"]),
    ]));
    assert_eq!(
        f.facet(song, Facet::Artist),
        ["Tyler, The Creator", "Kali Uchis"]
    );
    assert_eq!(f.facet(song, Facet::Genre), ["Hip Hop / Rap", "R&B"]);
}

#[test]
fn genres_and_styles_split_on_their_own_separators() {
    let f = fixture();
    let song = f.add(song(&[
        ("GENRE", &["Electronic / Folk, World, & Country"]),
        ("STYLE", &["House; deep house; Deep House \\\\ Techno"]),
    ]));
    assert_eq!(
        f.facet(song, Facet::Genre),
        ["Electronic", "Folk, World, & Country"]
    );
    assert_eq!(
        f.facet(song, Facet::Style),
        ["House", "deep house", "Techno"]
    );
    assert_eq!(f.names("genre"), ["Electronic", "Folk, World, & Country"]);
    assert_eq!(f.names("style"), ["deep house", "House", "Techno"]);
}

#[test]
fn a_song_can_override_the_separators() {
    let f = fixture();
    let song = f.add(artist("Simon & Garfunkel x Someone"));
    let other = f.add(artist("Simon & Garfunkel"));
    assert_eq!(
        f.facet(song, Facet::Artist),
        ["Simon", "Garfunkel x Someone"]
    );

    set_song_separators(&f.library, song, "artist", Some(&[" x "])).unwrap();

    assert_eq!(
        song_separators(&f.library, song, "ARTIST").unwrap(),
        Some(vec![" x ".to_owned()])
    );
    assert_eq!(
        f.facet(song, Facet::Artist),
        ["Simon & Garfunkel", "Someone"]
    );
    assert_eq!(f.facet(other, Facet::Artist), ["Simon", "Garfunkel"]);
    // Survives a full re-derivation.
    rederive_all(&f.library).unwrap();
    assert_eq!(
        f.facet(song, Facet::Artist),
        ["Simon & Garfunkel", "Someone"]
    );

    set_song_separators(&f.library, song, "ARTIST", None).unwrap();
    assert_eq!(song_separators(&f.library, song, "ARTIST").unwrap(), None);
    assert_eq!(
        f.facet(song, Facet::Artist),
        ["Simon", "Garfunkel x Someone"]
    );
}

#[test]
fn changing_separators_rederives_every_song_and_entity() {
    let f = fixture();
    let song = f.add(artist("A ft. B"));
    assert_eq!(f.names("artist"), ["A ft. B"]);

    set_separators(&f.library, "ARTIST", &[", ", " ft. "]).unwrap();

    assert_eq!(f.facet(song, Facet::Artist), ["A", "B"]);
    assert_eq!(f.names("artist"), ["A", "B"]);
    assert_eq!(separators(&f.library, "ARTIST").unwrap(), [", ", " ft. "]);
}

#[test]
fn a_library_setting_chooses_the_field_that_feeds_a_facet() {
    let f = fixture();
    let song = f.add(song(&[
        ("GENRE", &["Electronic"]),
        ("GROUPING", &["House / Garage"]),
    ]));
    assert!(f.facet(song, Facet::Style).is_empty());

    set_facet_field(&f.library, Facet::Style, "grouping").unwrap();

    assert_eq!(facet_field(&f.library, Facet::Style).unwrap(), "GROUPING");
    // Separators belong to the Tag field: GROUPING has none of its own yet.
    assert_eq!(f.facet(song, Facet::Style), ["House / Garage"]);
    set_separators(&f.library, "GROUPING", &[" / "]).unwrap();
    assert_eq!(f.facet(song, Facet::Style), ["House", "Garage"]);
}

#[test]
fn rederiving_a_song_drops_values_and_albums_no_song_has_any_more() {
    let f = fixture();
    let song = f.add(song(&[
        ("ARTIST", &["Old Name"]),
        ("ALBUM", &["Old Album"]),
    ]));
    assert_eq!(f.names("artist"), ["Old Name"]);

    // The file's Tags changed and were read again.
    let id = song.0.as_bytes().to_vec();
    f.conn()
        .execute("DELETE FROM tag WHERE song_id = ?1", [&id])
        .unwrap();
    f.conn()
        .execute(
            "INSERT INTO tag (song_id, field, ord, value) VALUES (?1, 'ARTIST', 0, 'New Name')",
            [&id],
        )
        .unwrap();
    f.conn()
        .execute("UPDATE song SET album = NULL WHERE id = ?1", [&id])
        .unwrap();
    derive_songs(f.conn(), &[id]).unwrap();

    assert_eq!(f.names("artist"), ["New Name"]);
    assert!(f.albums().is_empty());
    assert_eq!(f.album_key_of(song), None);
}

#[test]
fn deleting_songs_leaves_no_artist_genre_style_or_album_without_songs() {
    let f = fixture();
    let gone = f.add(song(&[
        ("ARTIST", &["Only Here"]),
        ("GENRE", &["Gabber"]),
        ("STYLE", &["Hardcore"]),
        ("ALBUM", &["Lonely Album"]),
    ]));
    let kept = f.add(song(&[
        ("ARTIST", &["Shared"]),
        ("GENRE", &["House"]),
        ("ALBUM", &["Kept Album"]),
    ]));
    f.add(song(&[("ARTIST", &["Shared"])]));

    delete_songs(f.conn(), &[gone.0.as_bytes().to_vec()]).unwrap();

    assert_eq!(f.names("artist"), ["Shared"]);
    assert_eq!(f.names("genre"), ["House"]);
    assert!(f.names("style").is_empty());
    assert_eq!(f.albums(), [("Kept Album".into(), "Shared".into(), false)]);
    assert_eq!(f.facet(kept, Facet::Artist), ["Shared"]);
    let left: i64 = f
        .conn()
        .query_row("SELECT count(*) FROM song", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 2);
}

#[test]
fn incremental_and_full_derivation_agree() {
    let f = fixture();
    add_split_exception(&f.library, "ARTIST", "Earth, Wind & Fire").unwrap();
    for (artist, album) in [
        ("Earth, Wind & Fire, The Emotions", "Boogie"),
        ("Beyoncé & JAY-Z", "Everything Is Love"),
        ("Beyonce", "Lemonade"),
        ("Beyoncé", "lemonade"),
        ("KETTAMA", ""),
    ] {
        f.add(song(&[("ARTIST", &[artist]), ("ALBUM", &[album])]));
    }
    let snapshot = |f: &Fixture| {
        let facets: Vec<(Vec<u8>, String, i64, String, String)> = f
            .conn()
            .prepare("SELECT * FROM song_facet ORDER BY song_id, facet, ord")
            .unwrap()
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        (facets, f.names("artist"), f.albums())
    };
    let incremental = snapshot(&f);

    rederive_all(&f.library).unwrap();

    assert_eq!(snapshot(&f), incremental);
    assert_eq!(
        incremental.1,
        [
            "Beyoncé",
            "Earth, Wind & Fire",
            "JAY-Z",
            "KETTAMA",
            "The Emotions"
        ]
    );
    assert_eq!(incremental.2.len(), 3);
}

#[test]
fn tag_reading_derives_facets_and_albums() {
    use crate::scan::{read_tags, scan};
    use crate::tags::tests::{flac_with_serato, m4a_with_serato};

    let mut f = fixture();
    m4a_with_serato(&f.music, "Charli xcx/Brat/03.m4a", "Club classics");
    flac_with_serato(&f.music, "Various/b.flac");
    scan(&mut f.library, Uuid::now_v7()).unwrap();
    read_tags(&f.library, |_| {}).unwrap();

    let id = |rel_path: &str| {
        let bytes: Vec<u8> = f
            .conn()
            .query_row("SELECT id FROM song WHERE rel_path = ?1", [rel_path], |r| {
                r.get(0)
            })
            .unwrap();
        SongId(Uuid::from_slice(&bytes).unwrap())
    };
    let m4a = id("Charli xcx/Brat/03.m4a");
    assert_eq!(f.facet(m4a, Facet::Artist), ["Charli xcx", "Billie Eilish"]);
    assert_eq!(f.facet(m4a, Facet::Style), ["Hyperpop"]);
    // The m4a is marked as a compilation.
    assert_eq!(f.albums(), [("Brat".into(), VARIOUS_ARTISTS.into(), true)]);

    let flac = id("Various/b.flac");
    assert_eq!(f.facet(flac, Facet::Artist), ["One", "Two"]);
    assert_eq!(f.album_key_of(flac), None);
}

/// Run with `cargo test -p opentransorma-core --release -- --ignored --nocapture`.
#[test]
#[ignore = "derives 50k Songs; run by hand to measure"]
fn derives_50k_songs_in_seconds() {
    let f = fixture();
    let tx = f.conn().unchecked_transaction().unwrap();
    let mut ids = Vec::new();
    for n in 0..50_000 {
        let id = Uuid::now_v7();
        let (artist, album) = (n / 100, n / 10);
        tx.execute(
            "INSERT INTO song (id, root_folder_id, rel_path, tags_state, first_seen_at,
                               last_seen_at, title, album, album_artist)
             VALUES (?1, 1, ?2, 'read', 0, 0, ?3, ?4, ?5)",
            params![
                id.as_bytes(),
                format!("{n}.flac"),
                format!("Track {n}"),
                format!("Album {album}"),
                format!("Artist {artist}"),
            ],
        )
        .unwrap();
        for (field, value) in [
            ("TITLE", format!("Track {n}")),
            (
                "ARTIST",
                format!("Artist {artist}, Guest {} & Other {}", n % 7, n % 13),
            ),
            ("ALBUMARTIST", format!("Artist {artist}")),
            ("ALBUM", format!("Album {album}")),
            ("GENRE", format!("Genre {} / Genre {}", n % 20, n % 3)),
            ("STYLE", format!("Style {}", n % 50)),
        ] {
            tx.execute(
                "INSERT INTO tag (song_id, field, ord, value) VALUES (?1, ?2, 0, ?3)",
                params![id.as_bytes(), field, value],
            )
            .unwrap();
        }
        ids.push(id.as_bytes().to_vec());
    }
    tx.commit().unwrap();

    let started = Instant::now();
    let tx = f.conn().unchecked_transaction().unwrap();
    for batch in ids.chunks(200) {
        derive_songs(&tx, batch).unwrap();
    }
    tx.commit().unwrap();
    let incremental = started.elapsed();

    let started = Instant::now();
    rederive_all(&f.library).unwrap();
    let full = started.elapsed();

    println!("incremental, in batches of 200: {incremental:?}; full: {full:?}");
    let albums: i64 = f
        .conn()
        .query_row("SELECT count(*) FROM album", [], |r| r.get(0))
        .unwrap();
    assert_eq!(albums, 5_000);
    assert!(full.as_secs() < 10 && incremental.as_secs() < 30);
}
