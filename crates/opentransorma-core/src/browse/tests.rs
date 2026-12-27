use std::time::{Duration, Instant};

use rusqlite::params;
use uuid::Uuid;

use super::*;
use crate::app_data::AppData;
use crate::library::songs::{self, list_songs};

struct Fixture {
    _dir: tempfile::TempDir,
    library: Library,
    /// Bumped for each Song, as its `first_seen_at`.
    clock: std::cell::Cell<i64>,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let app = AppData::at(dir.path().join("app-data"));
    let music = dir.path().join("Music");
    std::fs::create_dir(&music).unwrap();
    let library = Library::create(&app, &music).unwrap();
    Fixture {
        _dir: dir,
        library,
        clock: std::cell::Cell::new(0),
    }
}

/// A Song as the tag readers record it.
#[derive(Default, Clone)]
struct Song {
    title: &'static str,
    artist: &'static str,
    album_artist: Option<&'static str>,
    album: Option<&'static str>,
    genre: Option<&'static str>,
    year: Option<i64>,
    disc: Option<i64>,
    track: Option<i64>,
    isrc: Option<&'static str>,
    compilation: bool,
}

fn track(title: &'static str, artist: &'static str) -> Song {
    Song {
        title,
        artist,
        ..Song::default()
    }
}

impl Song {
    fn on(mut self, album: &'static str, year: Option<i64>, track: i64) -> Self {
        self.album = Some(album);
        self.year = year;
        self.track = Some(track);
        self
    }
    fn by(mut self, album_artist: &'static str) -> Self {
        self.album_artist = Some(album_artist);
        self
    }
    fn genre(mut self, genre: &'static str) -> Self {
        self.genre = Some(genre);
        self
    }
    fn disc(mut self, disc: i64) -> Self {
        self.disc = Some(disc);
        self
    }
    fn isrc(mut self, isrc: &'static str) -> Self {
        self.isrc = Some(isrc);
        self
    }
    fn compilation(mut self) -> Self {
        self.compilation = true;
        self.album_artist = None;
        self
    }
}

impl Fixture {
    fn conn(&self) -> &Connection {
        self.library.conn()
    }

    /// Records a Song and derives it, as the tag readers do.
    fn add(&self, s: Song) -> SongId {
        let id = Uuid::now_v7();
        let seen = self.clock.get() + 1;
        self.clock.set(seen);
        self.conn()
            .execute(
                "INSERT INTO song (id, root_folder_id, rel_path, tags_state, first_seen_at,
                                   last_seen_at, title, album, album_artist, year, disc_no,
                                   track_no, isrc, is_compilation, duration_ms)
                 VALUES (?1, 1, ?2, 'read', ?3, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 60000)",
                params![
                    id.as_bytes(),
                    format!("{}/{}.flac", s.artist, s.title),
                    seen,
                    s.title,
                    s.album,
                    s.album_artist,
                    s.year,
                    s.disc,
                    s.track,
                    s.isrc,
                    s.compilation
                ],
            )
            .unwrap();
        let tags = [
            ("TITLE", Some(s.title)),
            ("ARTIST", Some(s.artist)),
            ("ALBUMARTIST", s.album_artist),
            ("ALBUM", s.album),
            ("GENRE", s.genre),
        ];
        for (field, value) in tags {
            if let Some(value) = value {
                self.conn()
                    .execute(
                        "INSERT INTO tag (song_id, field, ord, value) VALUES (?1, ?2, 0, ?3)",
                        params![id.as_bytes(), field, value],
                    )
                    .unwrap();
            }
        }
        facets::derive_songs(self.conn(), &[id.as_bytes().to_vec()]).unwrap();
        SongId(id)
    }

    /// A cloud-only file the scan found, whose Tags no device has read: no Tags, its
    /// file name only.
    fn add_cloud_only_unread(&self, rel_path: &str) -> SongId {
        let id = Uuid::now_v7();
        self.conn()
            .execute(
                "INSERT INTO song (id, root_folder_id, rel_path, tags_state, is_cloud_only,
                                   first_seen_at, last_seen_at)
                 VALUES (?1, 1, ?2, 'pending', 1, 99, 99)",
                params![id.as_bytes(), rel_path],
            )
            .unwrap();
        SongId(id)
    }

    fn play(&self, song: SongId, at: i64) {
        self.conn()
            .execute(
                "INSERT INTO play (id, song_id, started_at, tz_offset_min, played_ms,
                                   duration_ms, device_id)
                 VALUES (?1, ?2, ?3, 0, 60000, 60000, ?4)",
                params![
                    Uuid::now_v7().as_bytes(),
                    song.0.as_bytes(),
                    at,
                    Uuid::nil().as_bytes()
                ],
            )
            .unwrap();
    }

    fn grid(&self, grid: Grid) -> Vec<(String, usize)> {
        grid_page(&self.library, grid, 0, 100)
            .unwrap()
            .into_iter()
            .map(|t| (t.name, t.songs))
            .collect()
    }
}

fn titles(rows: &[SongRow]) -> Vec<&str> {
    rows.iter()
        .map(|r| r.title.as_deref().unwrap_or("?"))
        .collect()
}

fn names(tiles: &[Tile]) -> Vec<&str> {
    tiles.iter().map(|t| t.name.as_str()).collect()
}

fn owned(v: &[(&str, usize)]) -> Vec<(String, usize)> {
    v.iter().map(|(s, n)| (s.to_string(), *n)).collect()
}

#[test]
fn grids_list_each_facet_by_name_with_song_counts_a_page_at_a_time() {
    let f = fixture();
    f.add(
        track("One", "beta, Alpha")
            .on("Zed", Some(2001), 1)
            .genre("House / Techno"),
    );
    f.add(
        track("Two", "Alpha")
            .on("Ace", Some(1999), 1)
            .genre("house"),
    );
    f.add(track("Three", "Gamma").genre("Ambient"));

    assert_eq!(
        f.grid(Grid::Artists),
        owned(&[("Alpha", 2), ("beta", 1), ("Gamma", 1)])
    );
    assert_eq!(
        f.grid(Grid::Genres),
        owned(&[("Ambient", 1), ("House", 2), ("Techno", 1)])
    );
    assert_eq!(f.grid(Grid::Albums), owned(&[("Ace", 1), ("Zed", 1)]));
    assert_eq!(grid_count(&f.library, Grid::Artists).unwrap(), 3);
    assert_eq!(grid_count(&f.library, Grid::Styles).unwrap(), 0);

    let page: Vec<String> = grid_page(&f.library, Grid::Artists, 1, 1)
        .unwrap()
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(page, ["beta"]);

    let ace = &grid_page(&f.library, Grid::Albums, 0, 1).unwrap()[0];
    assert_eq!(ace.album_artist.as_deref(), Some("Alpha"));
    assert_eq!(ace.year, Some(1999));
    assert!(ace.cover.is_some());
}

#[test]
fn cloud_only_songs_not_read_yet_appear_only_in_files_and_their_song_page() {
    let f = fixture();
    let known = f.add(
        track("Known", "Alpha")
            .on("Ace", Some(2000), 1)
            .genre("House"),
    );
    let unread = f.add_cloud_only_unread("Cloud/never read.m4a");
    // A Song waiting for its Tags whose derived rows are left over from an earlier read
    // stays out too.
    let leftover = f.add(
        track("Stale", "Ghost")
            .on("Haunt", Some(2000), 1)
            .genre("Ghostly"),
    );
    f.conn()
        .execute(
            "UPDATE song SET tags_state = 'pending', is_cloud_only = 1 WHERE id = ?1",
            [leftover.0.as_bytes()],
        )
        .unwrap();

    // Files lists every Song, with the cloud-only flag for its badge.
    let files = list_songs(&f.library, "", 0, 100).unwrap();
    assert_eq!(files.len(), 3);
    assert!(
        files
            .iter()
            .any(|r| r.id == unread && r.cloud_only && r.title.is_none())
    );

    // No Facet view does.
    assert_eq!(f.grid(Grid::Artists), owned(&[("Alpha", 1)]));
    assert_eq!(f.grid(Grid::Genres), owned(&[("House", 1)]));
    assert_eq!(f.grid(Grid::Albums), owned(&[("Ace", 1)]));
    assert_eq!(grid_count(&f.library, Grid::Artists).unwrap(), 1);
    assert_eq!(grid_count(&f.library, Grid::Genres).unwrap(), 1);
    assert!(artist(&f.library, "Ghost").unwrap().is_none());
    assert!(
        tagged(&f.library, Tagged::Genre, "Ghostly")
            .unwrap()
            .is_none()
    );
    let alpha = artist(&f.library, "Alpha").unwrap().unwrap();
    assert_eq!(alpha.songs, 1);
    assert_eq!(alpha.albums[0].songs, 1);
    let ace = album(&f.library, "Alpha", "Ace").unwrap().unwrap();
    assert_eq!(titles(&ace.songs), ["Known"]);
    let house = tagged_songs(&f.library, Tagged::Genre, "house", 0, 100).unwrap();
    assert_eq!(titles(&house), ["Known"]);
    let queued: Vec<SongId> = queue_songs(&f.library, &QueueSource::Album { key: ace.key })
        .unwrap()
        .unwrap()
        .into_iter()
        .map(|q| q.song)
        .collect();
    assert_eq!(queued, [known]);
    f.play(leftover, 5);
    let home = home(&f.library).unwrap();
    assert!(home.recently_played.is_empty());
    assert_eq!(names(&home.genres), ["House"]);

    // Its own Song page still opens.
    let page = song(&f.library, unread).unwrap().unwrap();
    assert_eq!(page.details.song.rel_path, "Cloud/never read.m4a");
    assert!(page.appears_on.is_empty());
}

#[test]
fn an_artist_page_has_albums_by_year_then_appearances_then_loose_tracks() {
    let f = fixture();
    f.add(track("Late 1", "Alpha").on("Late", Some(2010), 1));
    // A guest on Alpha's own Album.
    f.add(
        track("Guest", "Gamma")
            .on("Late", Some(2010), 2)
            .by("Alpha"),
    );
    f.add(track("Undated 1", "Alpha").on("Undated", None, 1));
    f.add(track("Early 2", "Alpha").on("Early", Some(1999), 2));
    f.add(track("Early 1", "Alpha").on("Early", Some(1999), 1));
    f.add(
        track("Comp 1", "Alpha")
            .on("Hits", Some(2005), 1)
            .compilation(),
    );
    f.add(
        track("Comp 2", "Beta")
            .on("Hits", Some(2005), 2)
            .compilation(),
    );
    f.add(track("Zebra", "Alpha"));
    f.add(track("Apple", "Alpha, Beta"));
    f.add(track("Elsewhere", "Beta"));

    let alpha = artist(&f.library, "alpha").unwrap().unwrap();
    assert_eq!(alpha.name, "Alpha");
    assert_eq!(names(&alpha.albums), ["Early", "Late", "Undated"]);
    assert_eq!(names(&alpha.appears_on), ["Hits"]);
    assert_eq!(titles(&alpha.loose_tracks), ["Apple", "Zebra"]);
    assert_eq!(alpha.songs, 8);

    // Play follows the page; on an Album they appear on, only their own Songs.
    let queued: Vec<String> = queue_songs(&f.library, &QueueSource::Artist { key: alpha.key })
        .unwrap()
        .unwrap()
        .into_iter()
        .map(|q| {
            songs::song(&f.library, q.song)
                .unwrap()
                .unwrap()
                .title
                .unwrap()
        })
        .collect();
    assert_eq!(
        queued,
        [
            "Early 1",
            "Early 2",
            "Late 1",
            "Guest",
            "Undated 1",
            "Comp 1",
            "Apple",
            "Zebra"
        ]
    );

    // A jump-link made from a whole Artist Tag finds its first Artist.
    assert_eq!(
        artist(&f.library, "Alpha, Beta").unwrap().unwrap().name,
        "Alpha"
    );
    assert!(artist(&f.library, "Nobody").unwrap().is_none());

    // Various Artists has a page through its compilations.
    let various = artist(&f.library, "Various Artists").unwrap().unwrap();
    assert_eq!(names(&various.albums), ["Hits"]);
}

#[test]
fn an_album_page_lists_its_songs_by_disc_and_track() {
    let f = fixture();
    f.add(track("B2", "Alpha").on("Set", Some(2000), 2).disc(2));
    f.add(track("A2", "Alpha").on("Set", Some(2000), 2).disc(1));
    f.add(track("B1", "Alpha").on("Set", Some(2001), 1).disc(2));
    f.add(track("A1", "Alpha").on("Set", Some(2000), 1).disc(1));

    let set = album(&f.library, "ALPHA", "set").unwrap().unwrap();
    assert_eq!(set.title, "Set");
    assert_eq!(set.album_artist, "Alpha");
    assert_eq!(set.year, Some(2000));
    assert_eq!(set.duration_ms, 4 * 60_000);
    assert_eq!(titles(&set.songs), ["A1", "A2", "B1", "B2"]);
    assert!(album(&f.library, "Alpha", "Nope").unwrap().is_none());
}

#[test]
fn a_genre_page_names_its_top_artists_and_pages_its_songs_album_by_album() {
    let f = fixture();
    f.add(track("Loose", "Alpha").genre("House"));
    f.add(track("Z2", "Beta").on("Zed", None, 2).genre("House"));
    f.add(track("Z1", "Beta").on("Zed", None, 1).genre("House"));
    f.add(track("A1", "Beta").on("Ace", None, 1).genre("House"));
    f.add(track("Other", "Gamma").genre("Jazz"));

    let house = tagged(&f.library, Tagged::Genre, "house").unwrap().unwrap();
    assert_eq!(house.name, "House");
    assert_eq!(house.songs, 4);
    assert_eq!(names(&house.artists), ["Beta", "Alpha"]);

    let all = tagged_songs(&f.library, Tagged::Genre, &house.key, 0, 100).unwrap();
    assert_eq!(titles(&all), ["A1", "Z1", "Z2", "Loose"]);
    let page = tagged_songs(&f.library, Tagged::Genre, &house.key, 1, 2).unwrap();
    assert_eq!(titles(&page), ["Z1", "Z2"]);
    let queued = queue_songs(&f.library, &QueueSource::Genre { key: house.key })
        .unwrap()
        .unwrap();
    assert_eq!(
        queued.iter().map(|q| q.song).collect::<Vec<_>>(),
        all.iter().map(|r| r.id).collect::<Vec<_>>()
    );
    assert!(
        queue_songs(&f.library, &QueueSource::Folder { path: "".into() })
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_song_page_shows_every_album_its_recording_appears_on() {
    let f = fixture();
    let single = f.add(
        track("Hit", "Alpha")
            .on("Hit (Single)", Some(2000), 1)
            .isrc("GB-AAA-00-00001"),
    );
    let comp = f.add(
        track("Hit", "Alpha")
            .on("Now 1", Some(2001), 4)
            .compilation()
            .isrc("GBAAA0000001"),
    );
    f.add(
        track("Hit", "Alpha")
            .on("Debut", Some(2000), 3)
            .isrc("GBAAA0000001"),
    );
    f.add(track("Hit (Remix)", "Alpha").on("Remixes", Some(2002), 1));
    recordings::regroup_all(&f.library).unwrap();

    let page = song(&f.library, single).unwrap().unwrap();
    assert_eq!(names(&page.appears_on), ["Hit (Single)", "Debut", "Now 1"]);
    assert_eq!(page.copies.len(), 2);
    assert!(page.copies.iter().any(|c| c.id == comp));
    assert_eq!(page.details.artists, ["Alpha"]);
}

#[test]
fn home_shelves_show_recent_albums_and_the_biggest_genres() {
    let f = fixture();
    let old = f.add(track("Old", "Alpha").on("Old", None, 1).genre("Jazz"));
    let new = f.add(track("New", "Alpha").on("New", None, 1).genre("House"));
    f.add(track("Newer", "Beta").genre("House"));
    f.play(new, 10);
    f.play(old, 20);
    f.play(new, 5);

    let home = home(&f.library).unwrap();
    assert_eq!(names(&home.recently_added), ["New", "Old"]);
    assert_eq!(names(&home.recently_played), ["Old", "New"]);
    assert_eq!(names(&home.genres), ["House", "Jazz"]);
}

fn name(kind: &str, name: &str) -> Entity {
    let name = name.to_owned();
    match kind {
        "artist" => Entity::Artist { name },
        "genre" => Entity::Genre { name },
        _ => Entity::Style { name },
    }
}

fn on_album(artist: &str, title: &str) -> Entity {
    Entity::Album {
        artist: artist.into(),
        title: title.into(),
    }
}

#[test]
fn a_name_resolves_to_what_its_page_plays() {
    let f = fixture();
    f.add(
        track("One", "Alpha, Beta")
            .on("Ace", Some(2000), 1)
            .by("Alpha")
            .genre("House"),
    );
    f.add(track("Two", "Gamma").on("Hits", None, 1).compilation());
    f.add_cloud_only_unread("Cloud/never read.m4a");
    let resolved = |e: Entity| resolve(&f.library, &e).unwrap();
    let artist = |key: &str| Some(QueueSource::Artist { key: key.into() });

    assert_eq!(resolved(name("artist", "ALPHA")), artist("alpha"));
    // A whole Artist Tag finds its first Artist, as the link to the page does.
    assert_eq!(resolved(name("artist", "Beta, Alpha")), artist("beta"));
    assert_eq!(
        resolved(name("artist", "Various Artists")),
        artist("various artists")
    );
    assert_eq!(
        resolved(on_album("alpha", "ACE")),
        Some(QueueSource::Album {
            key: album_key("Alpha", "Ace")
        })
    );
    assert_eq!(
        resolved(name("genre", "house")),
        Some(QueueSource::Genre {
            key: "house".into()
        })
    );
    for gone in [
        name("artist", "Nobody"),
        name("genre", "Alpha"),
        name("style", "House"),
        on_album("Beta", "Ace"),
    ] {
        assert_eq!(resolved(gone.clone()), None, "{gone:?}");
    }
}

#[test]
fn info_sums_up_an_entitys_songs_from_the_database() {
    let f = fixture();
    let one = f.add(
        track("One", "Alpha")
            .on("Ace", Some(1999), 1)
            .genre("House / Techno"),
    );
    let two = f.add(
        track("Two", "Alpha")
            .on("Ace", Some(2003), 2)
            .genre("House"),
    );
    f.add(track("Loose", "Alpha").genre("Jazz"));
    f.play(one, 500);
    f.play(one, 900);
    f.play(two, 700);
    // The second file is in another folder of the Album's, and cloud-only: nothing reads
    // files, so neither matters. None of these files exist.
    for (id, path, codec) in [
        (one, "Alpha/Ace/CD1/1.flac", "FLAC"),
        (two, "Alpha/Ace/CD2/2.wav", "PCM"),
    ] {
        f.conn()
            .execute(
                "UPDATE song SET rel_path = ?2, codec = ?3, is_cloud_only = 1 WHERE id = ?1",
                params![id.0.as_bytes(), path, codec],
            )
            .unwrap();
    }

    let of = |e: Entity| {
        let source = resolve(&f.library, &e).unwrap().unwrap();
        info(&f.library, &source).unwrap().unwrap()
    };
    let ace = of(on_album("Alpha", "Ace"));
    assert_eq!((ace.songs, ace.duration_ms), (2, 120_000));
    assert_eq!((ace.first_year, ace.last_year), (Some(1999), Some(2003)));
    assert_eq!(ace.genres.names, ["House", "Techno"]);
    assert_eq!((ace.genres.more, ace.styles.names.len()), (0, 0));
    assert_eq!((ace.plays, ace.last_played_at), (3, Some(900)));
    assert_eq!((ace.first_added_at, ace.last_added_at), (1, 2));
    let formats: Vec<_> = ace.formats.iter().map(|c| (&*c.name, c.songs)).collect();
    assert_eq!(formats, [("FLAC", 1), ("WAV", 1)]);
    assert_eq!(ace.folders, ["Alpha/Ace"]);

    let alpha = of(name("artist", "Alpha"));
    assert_eq!((alpha.songs, alpha.plays), (3, 3));
    assert!(alpha.folders.is_empty(), "only an Album names its folder");
    // The loose track's codec isn't known: its file name tells the format.
    assert_eq!(alpha.formats[0].name, "FLAC");
    assert_eq!(alpha.formats[0].songs, 2);

    assert_eq!(of(name("genre", "Techno")).songs, 1);
}

#[test]
fn an_album_spread_over_unrelated_folders_lists_them_and_missing_files_dont_count() {
    let f = fixture();
    let mut ids = Vec::new();
    for (i, title) in ["One", "Two", "Three"].into_iter().enumerate() {
        ids.push(f.add(track(title, "Alpha").on("Ace", None, i as i64 + 1)));
    }
    let set = |id: SongId, path: &str, status: &str| {
        f.conn()
            .execute(
                "UPDATE song SET rel_path = ?2, status = ?3 WHERE id = ?1",
                params![id.0.as_bytes(), path, status],
            )
            .unwrap();
    };
    set(ids[0], "New/Ace/1.mp3", "present");
    set(ids[1], "Inbox/2.mp3", "present");
    set(ids[2], "Old/3.mp3", "missing");
    let source = resolve(&f.library, &on_album("Alpha", "Ace"))
        .unwrap()
        .unwrap();
    let folders = || info(&f.library, &source).unwrap().unwrap().folders;

    assert_eq!(folders(), ["Inbox", "New/Ace"]);
    set(ids[1], "New/Ace/2.mp3", "present");
    assert_eq!(folders(), ["New/Ace"]);
    set(ids[0], "1.mp3", "present");
    set(ids[1], "2.mp3", "present");
    assert_eq!(folders(), [""], "the Root Folder itself");
}

/// Browsing a 100k-Song Library: every page a view reads must be quick.
/// Run with `cargo test -p opentransorma-core --release -- --ignored --nocapture browse`.
#[test]
#[ignore = "builds a 100k-Song Library; run by hand to measure"]
fn browses_100k_songs_quickly() {
    const SONGS: usize = 100_000;
    let f = fixture();
    let tx = f.conn().unchecked_transaction().unwrap();
    let mut ids = Vec::with_capacity(SONGS);
    for i in 0..SONGS {
        let id = Uuid::now_v7();
        // 10k Albums of 10 Songs, by 8k Artists.
        let artist = format!("Artist {}", i / 10 % 8_000);
        let album = format!("Album {}", i / 10);
        let genre = ["Electronic", "Rock", "Jazz", "Pop", "Folk"][i % 5];
        tx.execute(
            "INSERT INTO song (id, root_folder_id, rel_path, tags_state, first_seen_at,
                               last_seen_at, title, album, album_artist, year, track_no)
             VALUES (?1, 1, ?2, 'read', ?3, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id.as_bytes(),
                format!("{artist}/{album}/{i}.flac"),
                i as i64,
                format!("Song {i}"),
                album,
                artist,
                1970 + (i % 50) as i64,
                (i % 10) as i64
            ],
        )
        .unwrap();
        for (field, value) in [
            ("TITLE", format!("Song {i}")),
            ("ARTIST", artist.clone()),
            ("ALBUMARTIST", artist.clone()),
            ("ALBUM", album.clone()),
            ("GENRE", genre.to_owned()),
            ("STYLE", format!("Style {}", i % 300)),
        ] {
            tx.execute(
                "INSERT INTO tag (song_id, field, ord, value) VALUES (?1, ?2, 0, ?3)",
                params![id.as_bytes(), field, value],
            )
            .unwrap();
        }
        if i % 3 == 0 {
            tx.execute(
                "INSERT INTO play (id, song_id, started_at, tz_offset_min, played_ms,
                                   duration_ms, device_id)
                 VALUES (?1, ?2, ?3, 0, 1, 1, ?4)",
                params![
                    Uuid::now_v7().as_bytes(),
                    id.as_bytes(),
                    i as i64,
                    Uuid::nil().as_bytes()
                ],
            )
            .unwrap();
        }
        ids.push(SongId(id));
    }
    facets::rederive_all_in(&tx).unwrap();
    tx.commit().unwrap();

    let mut worst = (Duration::ZERO, "");
    let mut time = |what: &'static str, run: &dyn Fn()| {
        let took = (0..3)
            .map(|_| {
                let start = Instant::now();
                run();
                start.elapsed()
            })
            .min()
            .unwrap();
        println!("{what}: {took:.2?}");
        if took > worst.0 {
            worst = (took, what);
        }
    };
    let l = &f.library;
    time("home", &|| drop(home(l).unwrap()));
    for grid in [Grid::Artists, Grid::Albums, Grid::Genres, Grid::Styles] {
        time("grid count", &|| {
            grid_count(l, grid).unwrap();
        });
        time("grid first page", &|| {
            drop(grid_page(l, grid, 0, 200).unwrap())
        });
        time("grid last page", &|| {
            drop(grid_page(l, grid, 9_800, 200).unwrap())
        });
    }
    time("artist page", &|| drop(artist(l, "Artist 7").unwrap()));
    time("album page", &|| {
        drop(album(l, "Artist 70", "Album 70").unwrap())
    });
    time("genre page", &|| {
        drop(tagged(l, Tagged::Genre, "Electronic").unwrap())
    });
    time("genre songs, first page", &|| {
        drop(tagged_songs(l, Tagged::Genre, "electronic", 0, 200).unwrap())
    });
    time("genre songs, last page", &|| {
        drop(tagged_songs(l, Tagged::Genre, "electronic", 19_800, 200).unwrap())
    });
    time("song page", &|| drop(song(l, ids[500]).unwrap()));
    time("play a genre (20k Songs)", &|| {
        drop(
            queue_songs(
                l,
                &QueueSource::Genre {
                    key: "electronic".into(),
                },
            )
            .unwrap(),
        )
    });
    for source in [
        QueueSource::Genre {
            key: "electronic".into(),
        },
        QueueSource::Artist {
            key: "artist 7".into(),
        },
        QueueSource::Album {
            key: album_key("Artist 70", "Album 70"),
        },
    ] {
        time("info", &|| drop(info(l, &source).unwrap().unwrap()));
    }
    println!("slowest: {} {:.2?}", worst.1, worst.0);
    assert!(
        worst.0 < Duration::from_millis(250),
        "{} took {:?}",
        worst.1,
        worst.0
    );
}
