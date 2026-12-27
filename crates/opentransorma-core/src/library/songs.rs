//! Read-only lookups of Songs in the working copy, for the app's Files view and for
//! finding a Song's file when it plays.
//!
//! Folders are root-relative and `/`-separated, like `song.rel_path`; `""` is the Root
//! Folder itself. The Files tab is a tree: each folder shows its subfolders
//! ([`folder_contents`]) and the Songs directly in it ([`list_files`]), by `rel_path`,
//! so a position on screen is a position in [`files_in_folder`].

use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use uuid::Uuid;

use super::Library;
use crate::queue::SongId;

/// The error type of these lookups.
pub type SqlError = rusqlite::Error;

/// A Song as the Files view lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SongRow {
    pub id: SongId,
    /// Relative to the Root Folder, `/`-separated.
    pub rel_path: String,
    /// `None` until its Tags are read (or if it has no title).
    pub title: Option<String>,
    /// The first `ARTIST` Tag value, as written in the file.
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    /// `present`, `missing`, `unresolved` or `unimportable`.
    pub status: String,
    pub cloud_only: bool,
    /// `read`, `pending` or `stale`.
    pub tags_state: String,
}

/// Where a Song's file is, and whether it can play from here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SongLocation {
    pub rel_path: String,
    pub status: String,
    pub cloud_only: bool,
}

/// A root-relative, `/`-separated path on this device, joined component by component
/// (so Windows verbatim `\\?\` roots stay valid).
pub fn absolute_path(root: &Path, rel_path: &str) -> PathBuf {
    rel_path
        .split('/')
        .filter(|part| !part.is_empty())
        .fold(root.to_owned(), |p, part| p.join(part))
}

/// `path` relative to `root`, `/`-separated, if it is inside it.
///
/// On Windows one of them may be in the `\\?\` form `canonicalize` gives and the other
/// not (a file watcher's event, a path the user picked); they are compared without it.
pub fn relative_path(root: &Path, path: &Path) -> Option<String> {
    let rest = match path.strip_prefix(root) {
        Ok(rest) => rest.to_owned(),
        Err(_) => without_verbatim(path)
            .strip_prefix(without_verbatim(root))
            .ok()?
            .to_owned(),
    };
    let parts: Option<Vec<&str>> = rest.components().map(|c| c.as_os_str().to_str()).collect();
    Some(parts?.join("/"))
}

/// `path` without a Windows verbatim prefix: `\\?\C:\x` is `C:\x`, and
/// `\\?\UNC\server\share` is `\\server\share`. Other paths are returned as they are.
pub fn without_verbatim(path: &Path) -> PathBuf {
    let Some(s) = path.to_str() else {
        return path.to_owned();
    };
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_owned()
    }
}

/// The `rel_path` prefix of Songs inside `folder`, or `""` for the Root Folder.
fn prefix(folder: &str) -> String {
    let folder = folder.trim_matches('/');
    if folder.is_empty() {
        String::new()
    } else {
        format!("{folder}/")
    }
}

/// The `rel_path`s inside `folder` are those from `.0` up to (not including) `.1`, so
/// a query reads only that part of the `song_path` index. A prefix ends in `/`, and `0`
/// is the character after it; the Root Folder's range ends past any path.
fn range(folder: &str) -> (String, String) {
    let prefix = prefix(folder);
    let end = match prefix.strip_suffix('/') {
        Some(folder) => format!("{folder}0"),
        None => char::MAX.to_string(),
    };
    (prefix, end)
}

/// Songs inside the folder whose range is `?1..?2`, its subfolders included. v1
/// Libraries have exactly one Root Folder; naming it lets SQLite use the `song_path`
/// index.
const IN_RANGE: &str = "root_folder_id = (SELECT min(id) FROM root_folder)
    AND rel_path >= ?1 AND rel_path < ?2";

/// Songs directly in the folder whose range is `?1..?2`, not in a subfolder.
const DIRECTLY_IN: &str = "root_folder_id = (SELECT min(id) FROM root_folder)
    AND rel_path >= ?1 AND rel_path < ?2
    AND instr(substr(rel_path, length(?1) + 1), '/') = 0";

/// How many Songs are in `folder`, its subfolders included.
pub fn count_songs(library: &Library, folder: &str) -> rusqlite::Result<usize> {
    let (from, to) = range(folder);
    library.conn().query_row(
        &format!("SELECT count(*) FROM song WHERE {IN_RANGE}"),
        [from, to],
        |r| r.get::<_, i64>(0).map(|n| n as usize),
    )
}

/// A folder inside another, with how many Songs it holds (its subfolders included).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Subfolder {
    pub name: String,
    pub songs: usize,
}

/// What a folder holds: one level of the Files tree.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FolderContents {
    /// The folders directly inside that hold Songs, by name (case ignored).
    pub subfolders: Vec<Subfolder>,
    /// How many Songs are directly in the folder, not in a subfolder.
    pub files: usize,
}

impl FolderContents {
    /// Every Song in the folder, its subfolders included.
    pub fn songs(&self) -> usize {
        self.files + self.subfolders.iter().map(|f| f.songs).sum::<usize>()
    }
}

/// The subfolders of `folder` with their Song counts, and how many Songs are directly
/// in it, in one pass over the folder's part of the index. The paths arrive in index
/// order, where each subfolder's are side by side, so counting needs no sort.
pub fn folder_contents(library: &Library, folder: &str) -> rusqlite::Result<FolderContents> {
    let (from, to) = range(folder);
    let skip = from.len();
    let mut stmt = library.conn().prepare_cached(&format!(
        "SELECT rel_path FROM song WHERE {IN_RANGE} ORDER BY rel_path"
    ))?;
    let mut contents = FolderContents::default();
    let mut rows = stmt.query([from, to])?;
    while let Some(r) = rows.next()? {
        let path = r.get_ref(0)?.as_str()?;
        let rest = path.get(skip..).unwrap_or_default();
        match rest.split_once('/') {
            None => contents.files += 1,
            Some((name, _)) => match contents.subfolders.last_mut() {
                Some(last) if last.name == name => last.songs += 1,
                _ => contents.subfolders.push(Subfolder {
                    name: name.to_owned(),
                    songs: 1,
                }),
            },
        }
    }
    // By name, case ignored (as SQLite's NOCASE does: ASCII letters only).
    contents.subfolders.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(contents)
}

/// `limit` Songs of `folder` (its subfolders included) from `offset`, by `rel_path`.
pub fn list_songs(
    library: &Library,
    folder: &str,
    offset: usize,
    limit: usize,
) -> rusqlite::Result<Vec<SongRow>> {
    let (from, to) = range(folder);
    let mut stmt = library.conn().prepare_cached(&format!(
        "SELECT {ROW_COLUMNS} FROM song WHERE {IN_RANGE}
         ORDER BY rel_path, id
         LIMIT ?3 OFFSET ?4"
    ))?;
    stmt.query_map(params![from, to, n(limit), n(offset)], row)?
        .collect()
}

/// `limit` of the Songs directly in `folder` (not in a subfolder) from `offset`, by
/// `rel_path`: the files of one folder in the Files tree.
pub fn list_files(
    library: &Library,
    folder: &str,
    offset: usize,
    limit: usize,
) -> rusqlite::Result<Vec<SongRow>> {
    let (from, to) = range(folder);
    let mut stmt = library.conn().prepare_cached(&format!(
        "SELECT {ROW_COLUMNS} FROM song WHERE {DIRECTLY_IN}
         ORDER BY rel_path, id
         LIMIT ?3 OFFSET ?4"
    ))?;
    stmt.query_map(params![from, to, n(limit), n(offset)], row)?
        .collect()
}

/// Every Song directly in `folder`, in the order [`list_files`] lists them, with its
/// first Artist (for shuffle), to start a Queue from.
pub fn files_in_folder(
    library: &Library,
    folder: &str,
) -> rusqlite::Result<Vec<(SongId, Option<String>)>> {
    let (from, to) = range(folder);
    let mut stmt = library.conn().prepare(&format!(
        "SELECT id, (SELECT value FROM tag WHERE tag.song_id = song.id AND field = 'ARTIST'
                     ORDER BY ord LIMIT 1)
         FROM song WHERE {DIRECTLY_IN}
         ORDER BY rel_path, id"
    ))?;
    stmt.query_map([from, to], |r| Ok((song_id(r.get(0)?)?, r.get(1)?)))?
        .collect()
}

/// Where a Song is in the Files tree: its folder, and its position among the files
/// [`list_files`] lists there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePosition {
    pub folder: String,
    pub index: usize,
}

/// The folder and position of Song `id` in the Files tree, if it is in the Library.
pub fn file_position(library: &Library, id: SongId) -> rusqlite::Result<Option<FilePosition>> {
    let conn = library.conn();
    let Some(rel_path) = conn
        .query_row(
            "SELECT rel_path FROM song WHERE id = ?1",
            [id.0.as_bytes()],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let folder = rel_path
        .rfind('/')
        .map_or_else(String::new, |cut| rel_path[..cut].to_owned());
    let (from, to) = range(&folder);
    let index = conn.query_row(
        &format!(
            "SELECT count(*) FROM song WHERE {DIRECTLY_IN}
             AND (rel_path < ?3 OR (rel_path = ?3 AND id < ?4))"
        ),
        params![from, to, rel_path, id.0.as_bytes()],
        |r| r.get::<_, i64>(0),
    )? as usize;
    Ok(Some(FilePosition { folder, index }))
}

/// A count or position as SQLite takes it.
fn n(v: usize) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// One Song, as [`list_songs`] would show it.
pub fn song(library: &Library, id: SongId) -> rusqlite::Result<Option<SongRow>> {
    library
        .conn()
        .query_row(
            &format!("SELECT {ROW_COLUMNS} FROM song WHERE id = ?1"),
            [id.0.as_bytes()],
            row,
        )
        .optional()
}

/// Where a Song's file is.
pub fn song_location(library: &Library, id: SongId) -> rusqlite::Result<Option<SongLocation>> {
    library
        .conn()
        .query_row(
            "SELECT rel_path, status, is_cloud_only FROM song WHERE id = ?1",
            [id.0.as_bytes()],
            |r| {
                Ok(SongLocation {
                    rel_path: r.get(0)?,
                    status: r.get(1)?,
                    cloud_only: r.get(2)?,
                })
            },
        )
        .optional()
}

/// The Song at a root-relative path, preferring a present one.
pub fn song_at(library: &Library, rel_path: &str) -> rusqlite::Result<Option<SongId>> {
    library
        .conn()
        .query_row(
            "SELECT id FROM song WHERE rel_path = ?1
             ORDER BY status = 'present' DESC LIMIT 1",
            [rel_path],
            |r| song_id(r.get(0)?),
        )
        .optional()
}

/// The columns [`row`] reads, from the `song` table (named `song`).
pub(crate) const ROW_COLUMNS: &str = "song.id, song.rel_path, song.title, song.album,
    song.duration_ms, song.status, song.is_cloud_only, song.tags_state,
    (SELECT value FROM tag WHERE tag.song_id = song.id AND field = 'ARTIST'
     ORDER BY ord LIMIT 1)";

/// A [`SongRow`] from a query that selects [`ROW_COLUMNS`] first.
pub(crate) fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SongRow> {
    Ok(SongRow {
        id: song_id(r.get(0)?)?,
        rel_path: r.get(1)?,
        title: r.get(2)?,
        album: r.get(3)?,
        duration_ms: r.get(4)?,
        status: r.get(5)?,
        cloud_only: r.get(6)?,
        tags_state: r.get(7)?,
        artist: r.get(8)?,
    })
}

pub(crate) fn song_id(bytes: Vec<u8>) -> rusqlite::Result<SongId> {
    Uuid::from_slice(&bytes).map(SongId).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Blob, e.into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_data::AppData;

    #[cfg(windows)]
    #[test]
    fn relative_paths_ignore_the_verbatim_prefix() {
        let rel = |root: &str, path: &str| relative_path(Path::new(root), Path::new(path));
        assert_eq!(
            rel(r"\\?\C:\Music", r"C:\Music\A\b.flac").as_deref(),
            Some("A/b.flac")
        );
        assert_eq!(
            rel(r"C:\Music", r"\\?\C:\Music\A\b.flac").as_deref(),
            Some("A/b.flac")
        );
        assert_eq!(
            rel(r"\\?\UNC\nas\share\Music", r"\\nas\share\Music\b.flac").as_deref(),
            Some("b.flac")
        );
        assert_eq!(rel(r"\\?\C:\Music", r"C:\Other\b.flac"), None);
    }

    #[test]
    fn relative_paths_are_slash_separated_and_inside_the_root() {
        let root = Path::new("/r/Music");
        assert_eq!(
            relative_path(root, &root.join("A").join("b.flac")).as_deref(),
            Some("A/b.flac")
        );
        assert_eq!(relative_path(root, Path::new("/r/Other/b.flac")), None);
    }

    fn library_with(paths: &[&str]) -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let app = AppData::at(dir.path().join("app-data"));
        let music = dir.path().join("Music");
        std::fs::create_dir(&music).unwrap();
        let library = Library::create(&app, &music).unwrap();
        for (i, path) in paths.iter().enumerate() {
            let id = Uuid::now_v7();
            library
                .conn()
                .execute(
                    "INSERT INTO song (id, root_folder_id, rel_path, title, status,
                                       is_cloud_only, first_seen_at, last_seen_at)
                     VALUES (?1, 1, ?2, ?3, ?4, ?5, 0, 0)",
                    params![
                        id.as_bytes(),
                        path,
                        format!("Title {i}"),
                        if path.contains("gone") {
                            "missing"
                        } else {
                            "present"
                        },
                        path.contains("cloud"),
                    ],
                )
                .unwrap();
            library
                .conn()
                .execute(
                    "INSERT INTO tag (song_id, field, ord, value) VALUES (?1, 'ARTIST', 0, ?2)",
                    params![id.as_bytes(), format!("Artist {i}")],
                )
                .unwrap();
        }
        (dir, library)
    }

    #[test]
    fn lists_songs_in_a_folder_by_path_in_pages() {
        let (_dir, library) = library_with(&["b.flac", "A/x.mp3", "A/B/y.mp3", "Ab.mp3", "a.wav"]);

        assert_eq!(count_songs(&library, "").unwrap(), 5);
        assert_eq!(count_songs(&library, "A").unwrap(), 2);
        let all: Vec<_> = list_songs(&library, "", 0, 100)
            .unwrap()
            .into_iter()
            .map(|s| s.rel_path)
            .collect();
        assert_eq!(all, ["A/B/y.mp3", "A/x.mp3", "Ab.mp3", "a.wav", "b.flac"]);
        let page: Vec<_> = list_songs(&library, "", 1, 2)
            .unwrap()
            .into_iter()
            .map(|s| s.rel_path)
            .collect();
        assert_eq!(page, ["A/x.mp3", "Ab.mp3"]);
        let in_a: Vec<_> = list_songs(&library, "A/", 0, 100)
            .unwrap()
            .into_iter()
            .map(|s| s.rel_path)
            .collect();
        assert_eq!(in_a, ["A/B/y.mp3", "A/x.mp3"], "Ab.mp3 is not inside A");
    }

    #[test]
    fn rows_carry_tags_status_and_the_first_artist() {
        let (_dir, library) = library_with(&["gone.mp3", "cloud.m4a"]);
        let rows = list_songs(&library, "", 0, 10).unwrap();
        assert_eq!(rows[0].rel_path, "cloud.m4a");
        assert!(rows[0].cloud_only);
        assert_eq!(rows[0].artist.as_deref(), Some("Artist 1"));
        assert_eq!(rows[1].status, "missing");
        assert_eq!(rows[1].tags_state, "pending");
        assert_eq!(song(&library, rows[1].id).unwrap(), Some(rows[1].clone()));
    }

    #[test]
    fn lists_the_files_directly_in_a_folder_in_pages() {
        let (_dir, library) = library_with(&[
            "b.flac",
            "A/x.mp3",
            "A/B/y.mp3",
            "Ab.mp3",
            "a.wav",
            "A0.mp3",
        ]);
        let files = |folder: &str, offset, limit| -> Vec<String> {
            list_files(&library, folder, offset, limit)
                .unwrap()
                .into_iter()
                .map(|s| s.rel_path)
                .collect()
        };
        assert_eq!(files("", 0, 100), ["A0.mp3", "Ab.mp3", "a.wav", "b.flac"]);
        assert_eq!(files("", 1, 2), ["Ab.mp3", "a.wav"]);
        assert_eq!(files("A", 0, 100), ["A/x.mp3"], "not A0.mp3, Ab.mp3 or A/B");
        assert_eq!(files("A/B", 0, 100), ["A/B/y.mp3"]);
        assert!(files("nope", 0, 100).is_empty());
    }

    #[test]
    fn files_to_play_follow_the_listed_order() {
        let (_dir, library) = library_with(&["z.mp3", "a.mp3", "m/x.mp3"]);
        let listed: Vec<_> = list_files(&library, "", 0, 10)
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect();
        let queued: Vec<_> = files_in_folder(&library, "")
            .unwrap()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(listed.len(), 2, "not m/x.mp3");
        assert_eq!(listed, queued);
    }

    #[test]
    fn lists_subfolders_once_each_by_name_with_their_song_counts() {
        let (_dir, library) = library_with(&[
            "b.mp3",
            "Zed/a.mp3",
            "alpha/x/y.mp3",
            "alpha/x/w.mp3",
            "alpha/z.mp3",
        ]);
        let sub = |name: &str, songs| Subfolder {
            name: name.into(),
            songs,
        };
        let root = folder_contents(&library, "").unwrap();
        assert_eq!(root.subfolders, [sub("alpha", 3), sub("Zed", 1)]);
        assert_eq!(root.files, 1);
        assert_eq!(root.songs(), 5);
        let alpha = folder_contents(&library, "alpha").unwrap();
        assert_eq!(alpha.subfolders, [sub("x", 2)]);
        assert_eq!(alpha.files, 1);
        assert_eq!(folder_contents(&library, "Zed").unwrap().subfolders, []);
        assert_eq!(
            folder_contents(&library, "nope").unwrap(),
            FolderContents::default()
        );
    }

    #[test]
    fn finds_a_songs_folder_and_position_among_its_files() {
        let (_dir, library) = library_with(&["A/c.mp3", "A/a.mp3", "A/B/b.mp3", "root.mp3"]);
        let at = |path| file_position(&library, song_at(&library, path).unwrap().unwrap()).unwrap();
        let pos = |folder: &str, index| {
            Some(FilePosition {
                folder: folder.into(),
                index,
            })
        };
        assert_eq!(at("A/c.mp3"), pos("A", 1));
        assert_eq!(at("A/a.mp3"), pos("A", 0));
        assert_eq!(at("A/B/b.mp3"), pos("A/B", 0));
        assert_eq!(at("root.mp3"), pos("", 0));
        assert_eq!(file_position(&library, SongId(Uuid::nil())).unwrap(), None);
    }

    /// The Files tree on a 100k-Song Library: 8k Artist folders at the root, 10k Album
    /// folders, a folder of 5k files and a few loose ones. Run with
    /// `cargo test --release -p opentransorma-core files_tree_of_100k_songs -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing benchmark; run on demand"]
    fn files_tree_of_100k_songs_is_quick() {
        use std::time::{Duration, Instant};
        const SONGS: usize = 100_000;
        let (_dir, library) = library_with(&[]);
        let tx = library.conn().unchecked_transaction().unwrap();
        let mut big = Vec::new();
        for i in 0..SONGS {
            let path = match i {
                0..5_000 => format!("Big/{i:05}.flac"),
                5_000..5_050 => format!("loose {i}.flac"),
                _ => format!("Artist {}/Album {}/{i}.flac", i / 10 % 8_000, i / 10),
            };
            let id = Uuid::now_v7();
            tx.execute(
                "INSERT INTO song (id, root_folder_id, rel_path, title, first_seen_at, last_seen_at)
                 VALUES (?1, 1, ?2, ?3, 0, 0)",
                params![id.as_bytes(), path, format!("Song {i}")],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO tag (song_id, field, ord, value) VALUES (?1, 'ARTIST', 0, ?2)",
                params![id.as_bytes(), format!("Artist {}", i / 10 % 8_000)],
            )
            .unwrap();
            if i < 5_000 {
                big.push(SongId(id));
            }
        }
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
        let l = &library;
        time("root folder's contents", &|| {
            assert_eq!(folder_contents(l, "").unwrap().songs(), SONGS)
        });
        time("an Artist folder's contents", &|| {
            drop(folder_contents(l, "Artist 7").unwrap())
        });
        time("root folder's files", &|| {
            assert_eq!(list_files(l, "", 0, 200).unwrap().len(), 50)
        });
        time("an Album folder's files", &|| {
            assert_eq!(
                list_files(l, "Artist 7/Album 8007", 0, 200).unwrap().len(),
                10
            )
        });
        time("5k files, first page", &|| {
            drop(list_files(l, "Big", 0, 200).unwrap())
        });
        time("5k files, last page", &|| {
            drop(list_files(l, "Big", 4_800, 200).unwrap())
        });
        time("play 5k files", &|| {
            drop(files_in_folder(l, "Big").unwrap())
        });
        time("position of a file among 5k", &|| {
            assert_eq!(file_position(l, big[4_321]).unwrap().unwrap().index, 4_321)
        });
        println!("slowest: {} {:.2?}", worst.1, worst.0);
        assert!(
            worst.0 < Duration::from_millis(100),
            "{} took {:?}",
            worst.1,
            worst.0
        );
    }

    #[test]
    fn finds_a_songs_file() {
        let (_dir, library) = library_with(&["A/x.mp3", "cloud.m4a"]);
        let id = song_at(&library, "A/x.mp3").unwrap().unwrap();
        let location = song_location(&library, id).unwrap().unwrap();
        assert_eq!(location.rel_path, "A/x.mp3");
        assert_eq!(location.status, "present");
        assert!(!location.cloud_only);
        assert_eq!(song_at(&library, "nope.mp3").unwrap(), None);
        assert_eq!(song_location(&library, SongId(Uuid::nil())).unwrap(), None);
    }

    #[test]
    fn paths_join_and_split_component_by_component() {
        let root = Path::new("/m/Music");
        let abs = absolute_path(root, "A/B/c.flac");
        assert_eq!(abs, root.join("A").join("B").join("c.flac"));
        assert_eq!(relative_path(root, &abs).as_deref(), Some("A/B/c.flac"));
        assert_eq!(relative_path(root, Path::new("/elsewhere/c.flac")), None);
    }
}
