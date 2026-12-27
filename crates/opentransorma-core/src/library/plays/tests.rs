use std::path::PathBuf;

use super::*;
use crate::library::snapshot::SNAPSHOT_FILE;
use crate::library::{DivergenceChoice, Opened, PublishOutcome};

/// One Root Folder shared by two devices, each with its own app-data.
struct Fixture {
    _dir: tempfile::TempDir,
    laptop: AppData,
    desktop: AppData,
    music: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let laptop = AppData::at(dir.path().join("laptop")).with_device_name("Laptop");
    let desktop = AppData::at(dir.path().join("desktop")).with_device_name("Desktop");
    let music = dir.path().join("Music");
    std::fs::create_dir(&music).unwrap();
    Fixture {
        laptop,
        desktop,
        music: music.canonicalize().unwrap(),
        _dir: dir,
    }
}

impl Fixture {
    fn events(&self) -> PathBuf {
        self.music.join(LIBRARY_FOLDER).join(EVENTS_FOLDER)
    }

    fn song_path(&self) -> PathBuf {
        self.music.join("Album").join("01 Song.flac")
    }
}

/// 2026-12-05T10:00:00Z.
const DEC_5: i64 = 1_796_464_800_000;

const SONG: Uuid = Uuid::from_u128(0x0193_0000_0000_7000_8000_0000_0000_0001);

fn add_song(library: &Library) {
    let conn = library.conn();
    conn.execute(
        "INSERT INTO song (id, root_folder_id, rel_path, first_seen_at, last_seen_at,
                           duration_ms, title, album, album_artist)
         VALUES (?1, 1, 'Album/01 Song.flac', 0, 0, 200000, 'Song', 'Album', 'Band')",
        [SONG.as_bytes()],
    )
    .unwrap();
    for (ord, artist) in [(1, "Guest"), (0, "Band")] {
        conn.execute(
            "INSERT INTO tag (song_id, field, ord, value) VALUES (?1, 'ARTIST', ?2, ?3)",
            (SONG.as_bytes(), ord, artist),
        )
        .unwrap();
    }
    crate::facets::derive_songs(conn, &[SONG.as_bytes().to_vec()]).unwrap();
}

fn heard(path: PathBuf, started_at: i64) -> HeardPlay {
    HeardPlay {
        path,
        started_at,
        tz_offset_min: 60,
        played_ms: 120_000,
        duration_ms: Some(200_000),
    }
}

fn foreign_play(device_id: Uuid, started_at: i64) -> Play {
    Play {
        id: Uuid::now_v7(),
        song_id: Some(SongId(SONG)),
        started_at,
        tz_offset_min: -300,
        played_ms: 240_000,
        duration_ms: 600_000,
        device_id,
        artist: Some("Band".into()),
        artists: vec!["Band".into()],
        title: Some("Song".into()),
        album: Some("Album".into()),
        album_artist: Some("Band".into()),
    }
}

fn library(opened: Opened) -> Library {
    match opened {
        Opened::Library(library) => library,
        Opened::LeaseHeld(held) => panic!("lease held by {:?}", held.holder()),
    }
}

fn play_ids(library: &Library) -> Vec<Uuid> {
    let mut ids: Vec<Uuid> = library
        .listening_history(100)
        .unwrap()
        .iter()
        .map(|p| p.id)
        .collect();
    ids.sort();
    ids
}

fn folded_bytes(library: &Library, file: &str) -> Option<i64> {
    library
        .conn()
        .query_row(
            "SELECT folded_bytes FROM play_event_file WHERE file = ?1",
            [file],
            |r| r.get(0),
        )
        .optional()
        .unwrap()
}

#[test]
fn a_play_is_appended_to_the_event_file_then_inserted() {
    let f = fixture();
    let library = Library::create(&f.laptop, &f.music).unwrap();
    add_song(&library);
    let device = f.laptop.device().unwrap().device_id;

    let play = library
        .record_play(&f.laptop, &heard(f.song_path(), DEC_5))
        .unwrap()
        .unwrap();

    assert_eq!(play.song_id, Some(SongId(SONG)));
    assert_eq!(play.device_id, device);
    assert_eq!(play.id.get_version_num(), 7);
    assert_eq!(play.artist.as_deref(), Some("Band, Guest"));
    assert_eq!(play.artists, ["Band", "Guest"]);
    assert_eq!(play.title.as_deref(), Some("Song"));
    assert_eq!(play.album.as_deref(), Some("Album"));
    assert_eq!(play.album_artist.as_deref(), Some("Band"));

    let file = f.events().join(device.to_string()).join("2026-12.jsonl");
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text.lines().count(), 1);
    assert!(text.ends_with('\n'));
    let line: serde_json::Value = serde_json::from_str(text.trim_end()).unwrap();
    assert_eq!(line["v"], 1);
    assert_eq!(line["id"], play.id.to_string());
    assert_eq!(line["song_id"], SONG.to_string());
    assert_eq!(line["started_at"], DEC_5);
    assert_eq!(line["tz_offset_min"], 60);
    assert_eq!(line["played_ms"], 120_000);
    assert_eq!(line["duration_ms"], 200_000);
    assert_eq!(line["device_id"], device.to_string());
    assert_eq!(line["artist"], "Band, Guest");
    assert_eq!(line["artists"], serde_json::json!(["Band", "Guest"]));
    assert_eq!(line["album_artist"], "Band");

    assert_eq!(library.listening_history(10).unwrap(), [play]);
}

#[test]
fn a_path_outside_the_library_is_not_recorded() {
    let f = fixture();
    let library = Library::create(&f.laptop, &f.music).unwrap();
    add_song(&library);

    let elsewhere = f.music.join("Album").join("not a song.flac");
    assert_eq!(
        library
            .record_play(&f.laptop, &heard(elsewhere, DEC_5))
            .unwrap(),
        None
    );
    assert!(library.listening_history(10).unwrap().is_empty());
}

#[test]
fn play_counts_and_last_played_are_derived() {
    let f = fixture();
    let library = Library::create(&f.laptop, &f.music).unwrap();
    add_song(&library);
    assert_eq!(
        library.play_stats(SongId(SONG)).unwrap(),
        PlayStats::default()
    );

    for at in [DEC_5, DEC_5 + 600_000, DEC_5 - 600_000] {
        library
            .record_play(&f.laptop, &heard(f.song_path(), at))
            .unwrap();
    }

    assert_eq!(
        library.play_stats(SongId(SONG)).unwrap(),
        PlayStats {
            play_count: 3,
            last_played_at: Some(DEC_5 + 600_000),
        }
    );
    // Nothing about Plays is stored on the Song.
    let columns: Vec<String> = library
        .conn()
        .prepare("SELECT name FROM pragma_table_info('song')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(!columns.iter().any(|c| c.contains("play")));
}

#[test]
fn opening_folds_plays_from_other_devices() {
    let f = fixture();
    let mut laptop = Library::create(&f.laptop, &f.music).unwrap();
    add_song(&laptop);
    laptop.publish().unwrap();
    let id = laptop.id();
    laptop.close().unwrap();
    let phone = Uuid::new_v4();
    let theirs = foreign_play(phone, DEC_5);
    append_line(
        &f.events().join(phone.to_string()).join("2026-12.jsonl"),
        &event_line(&theirs),
    )
    .unwrap();

    let laptop = library(Library::open(&f.laptop, id).unwrap());

    assert_eq!(laptop.listening_history(10).unwrap(), [theirs]);
    assert_eq!(laptop.play_stats(SongId(SONG)).unwrap().play_count, 1);
}

#[test]
fn folding_twice_inserts_and_writes_nothing_new() {
    let f = fixture();
    let mut library = Library::create(&f.laptop, &f.music).unwrap();
    add_song(&library);
    library
        .record_play(&f.laptop, &heard(f.song_path(), DEC_5))
        .unwrap();
    let phone = Uuid::new_v4();
    append_line(
        &f.events().join(phone.to_string()).join("2026-12.jsonl"),
        &event_line(&foreign_play(phone, DEC_5)),
    )
    .unwrap();

    assert_eq!(library.fold_plays().unwrap(), 1, "only the phone's is new");
    library.publish().unwrap();
    assert!(!library.has_unpublished_changes());

    assert_eq!(library.fold_plays().unwrap(), 0);
    assert_eq!(library.fold_plays().unwrap(), 0);
    assert_eq!(library.listening_history(10).unwrap().len(), 2);
    assert!(
        !library.has_unpublished_changes(),
        "nothing new was written"
    );
}

#[test]
fn a_trailing_partial_line_waits_for_the_next_fold() {
    let f = fixture();
    let library = Library::create(&f.laptop, &f.music).unwrap();
    add_song(&library);
    let phone = Uuid::new_v4();
    let file = f.events().join(phone.to_string()).join("2026-12.jsonl");
    let first = foreign_play(phone, DEC_5);
    let second = foreign_play(phone, DEC_5 + 1);
    let mut bytes = event_line(&first);
    bytes.push(b'\n');
    let complete = bytes.len();
    let second_line = event_line(&second);
    let (head, tail) = second_line.split_at(20);
    bytes.extend_from_slice(head);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, &bytes).unwrap();
    let key = format!("{phone}/2026-12.jsonl");

    assert_eq!(library.fold_plays().unwrap(), 1);
    assert_eq!(folded_bytes(&library, &key), Some(complete as i64));

    // The rest of the line arrives (the writer finished, or the sync caught up).
    bytes.extend_from_slice(tail);
    bytes.push(b'\n');
    std::fs::write(&file, &bytes).unwrap();

    assert_eq!(library.fold_plays().unwrap(), 1);
    assert_eq!(folded_bytes(&library, &key), Some(bytes.len() as i64));
    let mut expected = vec![first.id, second.id];
    expected.sort();
    assert_eq!(play_ids(&library), expected);
}

#[test]
fn a_line_left_unfinished_by_a_crash_is_skipped_and_never_glued_onto() {
    let f = fixture();
    let library = Library::create(&f.laptop, &f.music).unwrap();
    add_song(&library);
    let device = f.laptop.device().unwrap().device_id;
    let file = f.events().join(device.to_string()).join("2026-12.jsonl");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"{\"v\":1,\"id\":\"01").unwrap();

    let play = library
        .record_play(&f.laptop, &heard(f.song_path(), DEC_5))
        .unwrap()
        .unwrap();

    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text.lines().count(), 2);
    // A fresh copy of the Library folds only the good line.
    library.conn().execute("DELETE FROM play", []).unwrap();
    library
        .conn()
        .execute("DELETE FROM play_event_file", [])
        .unwrap();
    assert_eq!(library.fold_plays().unwrap(), 1);
    assert_eq!(play_ids(&library), [play.id]);
}

#[test]
fn lines_from_a_newer_app_are_left_for_it() {
    let f = fixture();
    let library = Library::create(&f.laptop, &f.music).unwrap();
    let phone = Uuid::new_v4();
    let file = f.events().join(phone.to_string()).join("2026-12.jsonl");
    let old = foreign_play(phone, DEC_5);
    append_line(&file, &event_line(&old)).unwrap();
    let folded_before_newer = std::fs::metadata(&file).unwrap().len();
    append_line(&file, br#"{"v":2,"id":"x","something":"new"}"#).unwrap();
    append_line(&file, &event_line(&foreign_play(phone, DEC_5 + 1))).unwrap();

    assert_eq!(library.fold_plays().unwrap(), 1);
    assert_eq!(play_ids(&library), [old.id]);
    assert_eq!(
        folded_bytes(&library, &format!("{phone}/2026-12.jsonl")),
        Some(folded_before_newer as i64)
    );
}

#[test]
fn a_play_of_a_song_this_copy_lacks_keeps_its_names() {
    let f = fixture();
    let library = Library::create(&f.laptop, &f.music).unwrap();
    let phone = Uuid::new_v4();
    append_line(
        &f.events().join(phone.to_string()).join("2026-12.jsonl"),
        &event_line(&foreign_play(phone, DEC_5)),
    )
    .unwrap();

    assert_eq!(library.fold_plays().unwrap(), 1);
    let history = library.listening_history(10).unwrap();
    assert_eq!(history[0].song_id, None);
    assert_eq!(history[0].title.as_deref(), Some("Song"));
}

#[test]
fn plays_wait_in_app_data_while_the_root_folder_cannot_be_written() {
    let f = fixture();
    let library = Library::create(&f.laptop, &f.music).unwrap();
    add_song(&library);
    // Something in the way of the events folder: it can't be created.
    std::fs::create_dir_all(f.music.join(LIBRARY_FOLDER)).unwrap();
    std::fs::write(f.events(), b"").unwrap();

    let play = library
        .record_play(&f.laptop, &heard(f.song_path(), DEC_5))
        .unwrap()
        .unwrap();

    let pending = library.dir.join(PENDING_FILE);
    assert!(pending.exists());
    assert_eq!(play_ids(&library), [play.id], "still in Listening History");

    std::fs::remove_file(f.events()).unwrap();
    assert_eq!(library.fold_plays().unwrap(), 0, "already in the table");
    assert!(!pending.exists());
    let device = f.laptop.device().unwrap().device_id;
    let file = f.events().join(device.to_string()).join("2026-12.jsonl");
    let text = std::fs::read_to_string(file).unwrap();
    assert!(text.contains(&play.id.to_string()));
}

#[test]
fn a_read_only_device_still_logs_its_plays_for_the_lease_holder() {
    let f = fixture();
    let mut laptop = Library::create(&f.laptop, &f.music).unwrap();
    add_song(&laptop);
    laptop.publish().unwrap();
    let Opened::LeaseHeld(held) = Library::open_folder(&f.desktop, &f.music).unwrap() else {
        panic!("the laptop holds the lease");
    };
    let desktop = held.open_read_only().unwrap();

    let play = desktop
        .record_play(&f.desktop, &heard(f.song_path(), DEC_5))
        .unwrap()
        .unwrap();
    assert!(desktop.listening_history(10).unwrap().is_empty());

    assert_eq!(laptop.fold_plays().unwrap(), 1);
    assert_eq!(play_ids(&laptop), [play.id]);
}

/// The laptop publishes generation 1 and keeps the lease. The desktop, which never saw
/// that lease (offline), takes over, records a Play and publishes generation 2. The
/// laptop records a Play too. Returns the laptop, diverged, and both Plays.
fn diverged_with_plays_on_both_sides(f: &Fixture) -> (Library, Play, Play) {
    let lease_file = f.music.join(LIBRARY_FOLDER).join("lock.json");
    let mut laptop = Library::create(&f.laptop, &f.music).unwrap();
    add_song(&laptop);
    laptop.publish().unwrap();
    let laptop_lease = std::fs::read(&lease_file).unwrap();

    let Opened::LeaseHeld(held) = Library::open_folder(&f.desktop, &f.music).unwrap() else {
        panic!("the laptop holds the lease");
    };
    let mut desktop = held.take_over().unwrap();
    let theirs = desktop
        .record_play(&f.desktop, &heard(f.song_path(), DEC_5))
        .unwrap()
        .unwrap();
    desktop.publish().unwrap();
    drop(desktop);
    std::fs::write(&lease_file, laptop_lease).unwrap();

    let ours = laptop
        .record_play(&f.laptop, &heard(f.song_path(), DEC_5 + 1_000))
        .unwrap()
        .unwrap();
    assert!(matches!(
        laptop.publish().unwrap(),
        PublishOutcome::Diverged(_)
    ));
    (laptop, ours, theirs)
}

#[test]
fn keeping_theirs_keeps_our_plays() {
    let f = fixture();
    let (mut laptop, ours, theirs) = diverged_with_plays_on_both_sides(&f);

    let snapshot = f.music.join(LIBRARY_FOLDER).join(SNAPSHOT_FILE);
    laptop
        .resolve_divergence(DivergenceChoice::KeepTheirs(snapshot))
        .unwrap();

    let mut expected = vec![ours.id, theirs.id];
    expected.sort();
    assert_eq!(play_ids(&laptop), expected);
    assert_eq!(laptop.play_stats(SongId(SONG)).unwrap().play_count, 2);
}

#[test]
fn keeping_ours_keeps_their_plays() {
    let f = fixture();
    let (mut laptop, ours, theirs) = diverged_with_plays_on_both_sides(&f);

    laptop
        .resolve_divergence(DivergenceChoice::KeepOurs)
        .unwrap();

    let mut expected = vec![ours.id, theirs.id];
    expected.sort();
    assert_eq!(play_ids(&laptop), expected);
}

#[test]
fn rel_paths_are_slash_separated_under_the_root() {
    let root = Path::new("/music");
    assert_eq!(
        rel_path(root, &root.join("A").join("b.flac")).as_deref(),
        Some("A/b.flac")
    );
    assert_eq!(rel_path(root, Path::new("/elsewhere/b.flac")), None);
}

#[test]
fn artists_are_split_as_the_library_splits_them_at_play_time() {
    let f = fixture();
    let library = Library::create(&f.laptop, &f.music).unwrap();
    add_song(&library);
    library
        .conn()
        .execute("DELETE FROM tag WHERE field = 'ARTIST'", [])
        .unwrap();
    library
        .conn()
        .execute(
            "INSERT INTO tag (song_id, field, ord, value)
             VALUES (?1, 'ARTIST', 0, 'Tyler, The Creator, Kali Uchis')",
            [SONG.as_bytes()],
        )
        .unwrap();
    crate::facets::rederive_all(&library).unwrap();
    let artists = |at| {
        let heard = heard(f.song_path(), at);
        let play = library.record_play(&f.laptop, &heard).unwrap().unwrap();
        assert_eq!(
            play.artist.as_deref(),
            Some("Tyler, The Creator, Kali Uchis")
        );
        play.artists
    };

    assert_eq!(artists(DEC_5), ["Tyler", "The Creator", "Kali Uchis"]);
    crate::facets::add_split_exception(&library, "ARTIST", "Tyler, The Creator").unwrap();
    assert_eq!(artists(DEC_5 + 1), ["Tyler, The Creator", "Kali Uchis"]);

    // What was recorded stays as it was.
    let history = library.listening_history(10).unwrap();
    assert_eq!(history[0].artists, ["Tyler, The Creator", "Kali Uchis"]);
    assert_eq!(history[1].artists, ["Tyler", "The Creator", "Kali Uchis"]);
}

/// An event line as the app wrote it before Plays had `artists`.
fn old_line(play: &Play) -> Vec<u8> {
    let mut line: serde_json::Value = serde_json::from_slice(&event_line(play)).unwrap();
    line.as_object_mut().unwrap().remove("artists").unwrap();
    serde_json::to_vec(&line).unwrap()
}

#[test]
fn plays_without_artists_still_fold_from_event_files_and_from_pending() {
    let f = fixture();
    let library = Library::create(&f.laptop, &f.music).unwrap();
    add_song(&library);
    let device = f.laptop.device().unwrap().device_id;
    let phone = Uuid::new_v4();
    let theirs = foreign_play(phone, DEC_5);
    let waiting = foreign_play(device, DEC_5 + 1);
    append_line(
        &f.events().join(phone.to_string()).join("2026-12.jsonl"),
        &old_line(&theirs),
    )
    .unwrap();
    append_line(&library.dir.join(PENDING_FILE), &old_line(&waiting)).unwrap();

    assert_eq!(library.fold_plays().unwrap(), 2);

    let history = library.listening_history(10).unwrap();
    assert_eq!(history[0].id, waiting.id);
    assert_eq!(history[1].id, theirs.id);
    for play in history {
        assert_eq!(play.artist.as_deref(), Some("Band"));
        assert!(play.artists.is_empty());
    }
}

/// A line with `artists` as an app from before it reads it: the same `v`, and the
/// fields it knows.
#[test]
fn a_line_with_artists_still_reads_as_version_1() {
    #[derive(Deserialize)]
    struct OldPlay {
        id: Uuid,
        artist: Option<String>,
        title: Option<String>,
    }
    #[derive(Deserialize)]
    struct OldEvent {
        v: u32,
        #[serde(flatten)]
        play: OldPlay,
    }
    let play = foreign_play(Uuid::new_v4(), DEC_5);
    let line = event_line(&play);
    assert!(String::from_utf8_lossy(&line).contains("\"artists\""));
    let old: OldEvent = serde_json::from_slice(&line).unwrap();
    assert_eq!(old.v, 1);
    assert_eq!(old.play.id, play.id);
    assert_eq!(old.play.artist.as_deref(), Some("Band"));
    assert_eq!(old.play.title.as_deref(), Some("Song"));
}
