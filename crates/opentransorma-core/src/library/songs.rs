//! Read-only lookups of Songs in the working copy, for the app's Files view and for
//! finding a Song's file when it plays.
//!
//! Folders are root-relative and `/`-separated, like `song.rel_path`; `""` is the Root
//! Folder itself. Every list here is in the same order (by `rel_path`), so a position
//! on screen is a position in [`songs_in_folder`].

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
fn without_verbatim(path: &Path) -> PathBuf {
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

const IN_FOLDER: &str = "substr(rel_path, 1, length(?1)) = ?1";

/// How many Songs are in `folder`, its subfolders included.
pub fn count_songs(library: &Library, folder: &str) -> rusqlite::Result<usize> {
    library.conn().query_row(
        &format!("SELECT count(*) FROM song WHERE {IN_FOLDER}"),
        [prefix(folder)],
        |r| r.get::<_, i64>(0).map(|n| n as usize),
    )
}

/// The folders directly inside `folder` that hold Songs, by name.
pub fn subfolders(library: &Library, folder: &str) -> rusqlite::Result<Vec<String>> {
    let prefix = prefix(folder);
    let mut stmt = library.conn().prepare(&format!(
        "SELECT DISTINCT substr(rest, 1, instr(rest, '/') - 1) AS name
         FROM (SELECT substr(rel_path, length(?1) + 1) AS rest FROM song WHERE {IN_FOLDER})
         WHERE instr(rest, '/') > 0
         ORDER BY name COLLATE NOCASE"
    ))?;
    stmt.query_map([prefix], |r| r.get(0))?.collect()
}

/// `limit` Songs of `folder` (its subfolders included) from `offset`, by `rel_path`.
pub fn list_songs(
    library: &Library,
    folder: &str,
    offset: usize,
    limit: usize,
) -> rusqlite::Result<Vec<SongRow>> {
    let mut stmt = library.conn().prepare_cached(&format!(
        "SELECT id, rel_path, title, album, duration_ms, status, is_cloud_only, tags_state,
                (SELECT value FROM tag WHERE tag.song_id = song.id AND field = 'ARTIST'
                 ORDER BY ord LIMIT 1)
         FROM song WHERE {IN_FOLDER}
         ORDER BY rel_path, id
         LIMIT ?2 OFFSET ?3"
    ))?;
    let n = |v: usize| i64::try_from(v).unwrap_or(i64::MAX);
    stmt.query_map(params![prefix(folder), n(limit), n(offset)], |r| {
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
    })?
    .collect()
}

/// Every Song of `folder` in the order [`list_songs`] lists them, with its first
/// Artist (for shuffle), to start a Queue from.
pub fn songs_in_folder(
    library: &Library,
    folder: &str,
) -> rusqlite::Result<Vec<(SongId, Option<String>)>> {
    let mut stmt = library.conn().prepare(&format!(
        "SELECT id, (SELECT value FROM tag WHERE tag.song_id = song.id AND field = 'ARTIST'
                     ORDER BY ord LIMIT 1)
         FROM song WHERE {IN_FOLDER}
         ORDER BY rel_path, id"
    ))?;
    stmt.query_map([prefix(folder)], |r| Ok((song_id(r.get(0)?)?, r.get(1)?)))?
        .collect()
}

/// One Song, as [`list_songs`] would show it.
pub fn song(library: &Library, id: SongId) -> rusqlite::Result<Option<SongRow>> {
    library
        .conn()
        .query_row(
            "SELECT id, rel_path, title, album, duration_ms, status, is_cloud_only, tags_state,
                    (SELECT value FROM tag WHERE tag.song_id = song.id AND field = 'ARTIST'
                     ORDER BY ord LIMIT 1)
             FROM song WHERE id = ?1",
            [id.0.as_bytes()],
            |r| {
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
            },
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

fn song_id(bytes: Vec<u8>) -> rusqlite::Result<SongId> {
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
    fn songs_in_folder_follow_the_listed_order() {
        let (_dir, library) = library_with(&["z.mp3", "a.mp3", "m/x.mp3"]);
        let listed: Vec<_> = list_songs(&library, "", 0, 10)
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect();
        let queued: Vec<_> = songs_in_folder(&library, "")
            .unwrap()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(listed, queued);
    }

    #[test]
    fn lists_subfolders_once_each_by_name() {
        let (_dir, library) = library_with(&["b.mp3", "Zed/a.mp3", "alpha/x/y.mp3", "alpha/z.mp3"]);
        assert_eq!(subfolders(&library, "").unwrap(), ["alpha", "Zed"]);
        assert_eq!(subfolders(&library, "alpha").unwrap(), ["x"]);
        assert!(subfolders(&library, "Zed").unwrap().is_empty());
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
