use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::app_data::AppData;
use crate::library::Library;
use crate::scan::scan;
use crate::scan::walk::tests::touch;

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
    let library = Library::create(&app, &music).unwrap();
    Fixture {
        music: library.root_folder().to_owned(),
        library,
        device: Uuid::now_v7(),
        _dir: dir,
    }
}

fn write(root: &Path, rel: &str, bytes: &[u8]) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn set_mtime(path: &Path, ms: u64) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms))
        .unwrap();
}

/// The Root Folder as a `file://` URL path, e.g. `/private/var/…/Music` or
/// `/C:/Users/…/Music`.
fn url_path(root: &Path) -> String {
    let s = root.to_string_lossy();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s).replace('\\', "/");
    let s = if s.starts_with('/') {
        s
    } else {
        format!("/{s}")
    };
    s.replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23")
}

/// The rel paths of a Playlist's entries, in order.
fn entries(f: &Fixture, playlist_id: Uuid) -> Vec<String> {
    let mut stmt = f
        .library
        .conn()
        .prepare(
            "SELECT s.rel_path FROM playlist_entry e JOIN song s ON s.id = e.song_id
             WHERE e.playlist_id = ?1 ORDER BY e.ord",
        )
        .unwrap();
    stmt.query_map([playlist_id.as_bytes()], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn count(f: &Fixture, sql: &str) -> i64 {
    f.library.conn().query_row(sql, [], |r| r.get(0)).unwrap()
}

/// The names of the folders from the top level down to the Playlist's folder.
fn folder_path(f: &Fixture, playlist_id: Uuid) -> Vec<String> {
    let conn = f.library.conn();
    let mut folder: Option<Vec<u8>> = conn
        .query_row(
            "SELECT folder_id FROM playlist WHERE id = ?1",
            [playlist_id.as_bytes()],
            |r| r.get(0),
        )
        .unwrap();
    let mut names = Vec::new();
    while let Some(id) = folder {
        let (name, parent): (String, Option<Vec<u8>>) = conn
            .query_row(
                "SELECT name, parent_id FROM playlist_folder WHERE id = ?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        names.insert(0, name);
        folder = parent;
    }
    names
}

const PLAYLIST: &str = "Playlists/Ambient/ambient_electro.m3u";

/// A synthetic playlist shaped like the issue's `ambient_electro.m3u`: 28 entries with
/// `#0` suffixes, relative and absolute paths, Songs in several subfolders, plus one
/// entry that matches no Song. Returns the Songs' rel paths in playlist order.
fn ambient_electro(f: &Fixture) -> Vec<String> {
    let root = f.music.to_string_lossy().into_owned();
    let sep = std::path::MAIN_SEPARATOR;
    // (file on disk, entry as written in the playlist)
    let mut songs: Vec<(String, String)> = Vec::new();
    for n in 1..=10 {
        let rel = format!("Ambient/Artist A/Album/{n:02} Track.mp3");
        songs.push((rel.clone(), format!("../../{rel}#0")));
    }
    for n in 1..=8 {
        let rel = format!("Electro/Artist B/{n:02} Song.flac");
        let abs = format!("{root}{sep}{}", rel.replace('/', &sep.to_string()));
        songs.push((rel, format!("{abs}#0")));
    }
    for n in 1..=3 {
        let rel = format!("Playlists/Ambient/local {n:02}.m4a");
        songs.push((rel, format!("local {n:02}.m4a#0")));
    }
    for n in 1..=2 {
        // Written on a Windows PC where the Root Folder is C:\Users\dj\Music.
        songs.push((
            format!("Electro/Win/{n:02}.mp3"),
            format!("C:\\Users\\dj\\Music\\Electro\\Win\\{n:02}.mp3#0"),
        ));
    }
    for n in 1..=2 {
        songs.push((
            format!("Electro/Url/My Song {n:02}.mp3"),
            format!(
                "file://{}/Electro/Url/My%20Song%20{n:02}.mp3#0",
                url_path(&f.music)
            ),
        ));
    }
    // NFD on disk (as macOS often stores it), NFC in the playlist.
    songs.push((
        "Ambient/Cafe\u{301}.mp3".into(),
        "../../Ambient/Caf\u{e9}.mp3#0".into(),
    ));
    songs.push((
        "Ambient/Track #1.mp3".into(),
        "../../Ambient/Track #1.mp3#0".into(),
    ));
    songs.push(("Electro/Loud.MP3".into(), "../../electro/loud.mp3#0".into()));
    assert_eq!(songs.len(), 28);

    let mut text = String::from("#EXTM3U\r\n");
    for (i, (rel, entry)) in songs.iter().enumerate() {
        touch(&f.music, rel);
        if i == 14 {
            text.push_str("#EXTINF:200,Nobody - Not Here\r\n../../Ambient/Not Here.mp3#0\r\n");
        }
        text.push_str(&format!("#EXTINF:300,Artist - Title {i}\r\n{entry}\r\n"));
    }
    write(&f.music, PLAYLIST, text.as_bytes());
    songs.into_iter().map(|(rel, _)| rel).collect()
}

#[test]
fn the_first_scan_imports_a_playlist_with_hash_suffixes_and_mixed_paths() {
    let mut f = fixture();
    let expected = ambient_electro(&f);

    let report = scan(&mut f.library, f.device).unwrap();

    let import = &report.playlist_import;
    assert_eq!(import.imported.len(), 1);
    let imported = &import.imported[0];
    assert_eq!(imported.rel_path, PLAYLIST);
    assert_eq!(imported.entries, 28);
    assert_eq!(
        imported.unresolved,
        [super::UnresolvedEntry {
            ord: 14,
            entry: "../../Ambient/Not Here.mp3#0".into()
        }]
    );
    assert_eq!(entries(&f, imported.playlist_id), expected);

    let (name, source, kind): (String, String, String) = f
        .library
        .conn()
        .query_row(
            "SELECT name, source, kind FROM playlist WHERE id = ?1",
            [imported.playlist_id.as_bytes()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(name, "ambient_electro");
    assert_eq!(source, format!("imported:{PLAYLIST}"));
    assert_eq!(kind, "manual");
    assert_eq!(
        folder_path(&f, imported.playlist_id),
        ["Imported", "Playlists", "Ambient"]
    );

    // Stored for the Housekeeping Crate.
    let unresolved: (i64, String) = f
        .library
        .conn()
        .query_row(
            "SELECT u.ord, u.entry FROM playlist_import_unresolved u
             JOIN playlist_import i ON i.id = u.import_id WHERE i.rel_path = ?1",
            [PLAYLIST],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(unresolved, (14, "../../Ambient/Not Here.mp3#0".into()));
}

#[test]
fn a_changed_playlist_file_is_flagged_not_reimported() {
    let mut f = fixture();
    touch(&f.music, "a.mp3");
    touch(&f.music, "b.mp3");
    write(&f.music, "mix.m3u8", b"a.mp3\n");
    set_mtime(&f.music.join("mix.m3u8"), 1_700_000_000_000);
    let first = scan(&mut f.library, f.device).unwrap();
    let playlist_id = first.playlist_import.imported[0].playlist_id;

    write(&f.music, "mix.m3u8", b"a.mp3\nb.mp3\n");
    set_mtime(&f.music.join("mix.m3u8"), 1_800_000_000_000);
    let report = scan(&mut f.library, f.device).unwrap();

    assert!(report.playlist_import.imported.is_empty());
    assert_eq!(report.playlist_import.changed, ["mix.m3u8"]);
    assert_eq!(entries(&f, playlist_id), ["a.mp3"]);
    assert_eq!(count(&f, "SELECT count(*) FROM playlist"), 1);
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM playlist_import WHERE changed_at IS NOT NULL"
        ),
        1
    );

    // Still flagged, reported once.
    let again = scan(&mut f.library, f.device).unwrap();
    assert!(again.playlist_import.changed.is_empty());
    assert!(again.playlist_import.imported.is_empty());
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM playlist_import WHERE changed_at IS NOT NULL"
        ),
        1
    );
    assert_eq!(entries(&f, playlist_id), ["a.mp3"]);
}

#[test]
fn a_touched_but_unedited_playlist_file_is_not_flagged() {
    let mut f = fixture();
    touch(&f.music, "a.mp3");
    write(&f.music, "mix.m3u", b"a.mp3\n");
    set_mtime(&f.music.join("mix.m3u"), 1_700_000_000_000);
    scan(&mut f.library, f.device).unwrap();

    set_mtime(&f.music.join("mix.m3u"), 1_800_000_000_000);
    let report = scan(&mut f.library, f.device).unwrap();

    assert!(report.playlist_import.changed.is_empty());
    assert_eq!(
        count(&f, "SELECT mtime FROM playlist_import"),
        1_800_000_000_000
    );
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM playlist_import WHERE changed_at IS NOT NULL"
        ),
        0
    );
}

#[test]
fn new_playlist_files_are_imported_by_later_scans_and_old_ones_are_not_again() {
    let mut f = fixture();
    touch(&f.music, "a.mp3");
    write(&f.music, "one.m3u", b"a.mp3\n");
    let first = scan(&mut f.library, f.device).unwrap();
    assert_eq!(first.playlist_import.imported.len(), 1);
    // The user deletes the imported Playlist: its file isn't new, so it stays deleted.
    f.library
        .conn()
        .execute("DELETE FROM playlist", [])
        .unwrap();

    touch(&f.music, "Sub/b.mp3");
    write(&f.music, "Sub/two.m3u8", b"b.mp3\n../a.mp3\n");
    let report = scan(&mut f.library, f.device).unwrap();

    let imported = &report.playlist_import.imported;
    assert_eq!(imported.len(), 1);
    assert_eq!(imported[0].rel_path, "Sub/two.m3u8");
    assert_eq!(entries(&f, imported[0].playlist_id), ["Sub/b.mp3", "a.mp3"]);
    assert_eq!(
        folder_path(&f, imported[0].playlist_id),
        ["Imported", "Sub"]
    );
    assert_eq!(count(&f, "SELECT count(*) FROM playlist"), 1);
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM playlist_folder WHERE name = 'Imported'"
        ),
        1
    );
}

#[test]
fn a_playlist_at_the_top_of_the_root_folder_goes_straight_into_imported() {
    let mut f = fixture();
    touch(&f.music, "Caf\u{e9}.mp3");
    // Windows-1252: é = 0xE9.
    write(&f.music, "Old.m3u", b"#EXTM3U\r\nCaf\xE9.mp3\r\n");

    let report = scan(&mut f.library, f.device).unwrap();

    let imported = &report.playlist_import.imported[0];
    assert_eq!(entries(&f, imported.playlist_id), ["Caf\u{e9}.mp3"]);
    assert_eq!(folder_path(&f, imported.playlist_id), ["Imported"]);
}

#[test]
fn a_playlist_file_this_app_exported_is_not_imported() {
    let mut f = fixture();
    touch(&f.music, "a.mp3");
    let exported = format!(
        "#EXTM3U\n{}\n#EXTINF:-1,a\na.mp3\n",
        crate::playlists::EXPORT_MARKER
    );
    write(&f.music, "Exported.m3u8", exported.as_bytes());
    write(&f.music, "Theirs.m3u8", b"#EXTM3U\na.mp3\n");

    let report = scan(&mut f.library, f.device).unwrap();

    assert_eq!(report.playlist_import.imported.len(), 1);
    assert_eq!(count(&f, "SELECT count(*) FROM playlist_import"), 1);
}
