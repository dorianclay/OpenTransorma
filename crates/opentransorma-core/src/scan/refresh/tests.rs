use std::path::Path;

use lofty::config::WriteOptions;
use lofty::ogg::tag::VorbisComments;
use lofty::prelude::*;

use super::*;
use crate::app_data::AppData;
use crate::scan::walk::tests::touch;
use crate::scan::{read_tags, scan};
use crate::tags::tests::tone;

struct Fixture {
    _dir: tempfile::TempDir,
    music: PathBuf,
    library: Library,
    device: Uuid,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let app = AppData::at(dir.path().join("app-data"));
    let music = dir.path().join("Music");
    std::fs::create_dir(&music).unwrap();
    let mut library = Library::create(&app, &music).unwrap();
    let device = Uuid::now_v7();
    scan(&mut library, device).unwrap();
    Fixture {
        music: library.root_folder().to_owned(),
        library,
        device,
        _dir: dir,
    }
}

impl Fixture {
    fn scan(&mut self) {
        scan(&mut self.library, self.device).unwrap();
    }

    fn refresh(&self, rel_paths: &[&str]) -> Refresh {
        let paths: Vec<PathBuf> = rel_paths.iter().map(|p| self.music.join(p)).collect();
        refresh(&self.library, self.device, &paths).unwrap()
    }

    fn one<T: rusqlite::types::FromSql>(&self, sql: &str) -> T {
        self.library
            .conn()
            .query_row(sql, [], |r| r.get(0))
            .unwrap()
    }

    fn names(&self, table: &str) -> Vec<String> {
        self.library
            .conn()
            .prepare(&format!("SELECT name FROM {table} ORDER BY name"))
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }
}

/// A FLAC file with these Tags, as Mp3tag would leave it.
fn flac(dir: &Path, name: &str, title: &str, artist: &str, genre: &str) {
    let path = tone("tone.flac", dir, name);
    let mut tag = VorbisComments::new();
    tag.push("TITLE".into(), title.into());
    tag.push("ARTIST".into(), artist.into());
    tag.push("ALBUM".into(), format!("{artist} Album"));
    tag.push("GENRE".into(), genre.into());
    tag.save_to_path(&path, WriteOptions::default()).unwrap();
}

fn set_mtime(path: &Path, ms: u64) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms))
        .unwrap();
}

/// Everything the Library Database owns about the Song: a Playlist entry, a Play, a
/// Recording link and a Separator override.
fn attach_everything(library: &Library, song: &[u8]) {
    let conn = library.conn();
    let playlist = Uuid::now_v7().as_bytes().to_vec();
    conn.execute(
        "INSERT INTO playlist (id, name, ord) VALUES (?1, 'Mix', 0)",
        [&playlist],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO playlist_entry (playlist_id, ord, song_id) VALUES (?1, 0, ?2)",
        params![playlist, song],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO play (id, song_id, started_at, tz_offset_min, played_ms, duration_ms,
                           device_id)
         VALUES (?1, ?2, 0, 0, 1000, 1000, ?1)",
        params![Uuid::now_v7().as_bytes().as_slice(), song],
    )
    .unwrap();
    let other = Uuid::now_v7().as_bytes().to_vec();
    conn.execute(
        "INSERT INTO song (id, root_folder_id, rel_path, status, tags_state, first_seen_at,
                           last_seen_at)
         VALUES (?1, 1, 'elsewhere.flac', 'missing', 'read', 0, 0)",
        [&other],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO recording_link (song_id, other_song_id, kind, decided_at)
         VALUES (?1, ?2, 'link', 0)",
        params![song, other],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO separator_override (song_id, field, separator) VALUES (?1, 'ARTIST', '+')",
        [song],
    )
    .unwrap();
}

fn attachments(library: &Library, song: &[u8]) -> [i64; 4] {
    let count = |sql: &str| library.conn().query_row(sql, [song], |r| r.get(0)).unwrap();
    [
        count("SELECT count(*) FROM playlist_entry WHERE song_id = ?1"),
        count("SELECT count(*) FROM play WHERE song_id = ?1"),
        count("SELECT count(*) FROM recording_link WHERE song_id = ?1"),
        count("SELECT count(*) FROM separator_override WHERE song_id = ?1"),
    ]
}

#[test]
fn a_file_retagged_elsewhere_is_read_again_and_tags_win() {
    let mut f = fixture();
    flac(&f.music, "Album/a.flac", "Old Title", "Old Artist", "House");
    f.scan();
    read_tags(&f.library, |_| {}).unwrap();
    let id: Vec<u8> = f.one("SELECT id FROM song");
    attach_everything(&f.library, &id);

    // Mp3tag rewrites the file.
    flac(
        &f.music,
        "Album/a.flac",
        "New Title",
        "New Artist",
        "Techno",
    );
    set_mtime(&f.music.join("Album/a.flac"), 1_800_000_000_000);
    let report = f.refresh(&["Album/a.flac"]);

    assert_eq!(
        report,
        Refresh {
            updated: 1,
            to_read: 1,
            needs_scan: false
        }
    );
    assert_eq!(
        f.one::<String>("SELECT tags_state FROM song WHERE rel_path = 'Album/a.flac'"),
        "stale"
    );
    read_tags(&f.library, |_| {}).unwrap();

    let id_after: Vec<u8> = f.one("SELECT id FROM song WHERE rel_path = 'Album/a.flac'");
    assert_eq!(id_after, id, "same Song");
    assert_eq!(
        f.one::<String>("SELECT title FROM song WHERE rel_path = 'Album/a.flac'"),
        "New Title"
    );
    assert_eq!(attachments(&f.library, &id), [1, 1, 1, 1]);
    // The derived Artists, Genres and Albums follow the new Tags, with nothing left
    // over from the old ones.
    assert_eq!(f.names("artist"), ["New Artist"]);
    assert_eq!(f.names("genre"), ["Techno"]);
    assert_eq!(
        f.one::<String>("SELECT group_concat(title) FROM album"),
        "New Artist Album"
    );
}

#[test]
fn an_unchanged_file_keeps_its_tags() {
    let mut f = fixture();
    flac(&f.music, "a.flac", "Title", "Artist", "House");
    f.scan();
    read_tags(&f.library, |_| {}).unwrap();

    let report = f.refresh(&["a.flac", "a.flac"]);

    assert_eq!(
        (report.updated, report.to_read, report.needs_scan),
        (1, 0, false)
    );
    assert_eq!(f.one::<String>("SELECT tags_state FROM song"), "read");
}

#[test]
fn a_cloud_only_file_that_changed_is_marked_stale_and_not_read() {
    let mut f = fixture();
    touch(&f.music, "a.flac");
    f.scan();
    f.library
        .conn()
        .execute(
            "UPDATE song SET tags_state = 'read', is_cloud_only = 1, title = 'Cached'",
            [],
        )
        .unwrap();

    // What the walk and the watcher see of a cloud-only file that changed on another
    // device: a new size and modified time, contents still in the cloud.
    let mut walk = crate::scan::walk(&f.music).unwrap();
    walk.files[0].cloud_only = true;
    walk.files[0].size = 999;
    crate::scan::record(&mut f.library, f.device, &walk, now_ms(), &mut |_| None).unwrap();

    assert_eq!(f.one::<String>("SELECT tags_state FROM song"), "stale");
    assert_eq!(
        f.one::<String>("SELECT title FROM song"),
        "Cached",
        "kept meanwhile"
    );
    let progress = read_tags(&f.library, |_| {}).unwrap();
    assert_eq!(
        (progress.total, progress.cloud_only),
        (0, 1),
        "nothing downloaded"
    );
}

#[test]
fn new_moved_and_deleted_files_need_a_full_scan() {
    let mut f = fixture();
    touch(&f.music, "Album/a.flac");
    touch(&f.music, "Album/b.flac");
    f.scan();

    touch(&f.music, "Album/new.flac");
    assert!(
        f.refresh(&["Album/new.flac"]).needs_scan,
        "a new file may be a moved Song"
    );

    std::fs::remove_file(f.music.join("Album/b.flac")).unwrap();
    assert!(
        f.refresh(&["Album/b.flac"]).needs_scan,
        "a Song's file is gone"
    );

    std::fs::rename(f.music.join("Album"), f.music.join("Renamed")).unwrap();
    assert!(
        f.refresh(&["Album"]).needs_scan,
        "a folder of Songs is gone"
    );
    assert!(
        f.refresh(&["Renamed"]).needs_scan,
        "a folder with no Songs yet"
    );

    touch(&f.music, "Mix.m3u8");
    assert!(
        f.refresh(&["Mix.m3u8"]).needs_scan,
        "playlists are imported by the scan"
    );
}

#[test]
fn changes_the_scan_ignores_need_nothing() {
    let mut f = fixture();
    touch(&f.music, "Album/a.flac");
    touch(&f.music, "Album/cover.jpg");
    f.scan();
    std::fs::remove_file(f.music.join("Album/cover.jpg")).unwrap();
    touch(&f.music, ".opentransorma/snapshot.sqlite");
    touch(&f.music, "Album/.a.flac.tmp");
    touch(&f.music, "Album/notes.txt");

    let report = f.refresh(&[
        "Album",
        "Album/cover.jpg",
        ".opentransorma/snapshot.sqlite",
        "Album/.a.flac.tmp",
        "Album/notes.txt",
        "gone.txt",
    ]);
    let outside = refresh(
        &f.library,
        f.device,
        &[f.music.parent().unwrap().join("elsewhere.flac")],
    )
    .unwrap();

    assert_eq!(report, Refresh::default());
    assert_eq!(outside, Refresh::default());
}

#[test]
fn a_missing_songs_file_back_at_its_path_is_present_again() {
    let mut f = fixture();
    touch(&f.music, "a.flac");
    f.scan();
    let parked = f.music.parent().unwrap().join("a.flac");
    std::fs::rename(f.music.join("a.flac"), &parked).unwrap();
    f.scan();
    assert_eq!(f.one::<String>("SELECT status FROM song"), "missing");

    std::fs::rename(&parked, f.music.join("a.flac")).unwrap();
    let report = f.refresh(&["a.flac"]);

    assert!(!report.needs_scan);
    assert_eq!(f.one::<String>("SELECT status FROM song"), "present");
}
