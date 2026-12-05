//! `.m3u8` export (docs/spec/playlists.md, "Export").
//!
//! Every file is UTF-8 with `#EXTM3U`, then per Song `#EXTINF:<seconds>,<artist> -
//! <title>` and its path relative to the folder the file is saved in, with `/` between
//! folders (which players on every OS accept, and which the importer reads back). A path
//! that can't be made relative (another drive) is written absolute. Missing Songs keep
//! their place, at the path they were last seen at. Nothing is ever synced afterwards.
//!
//! The second line is [`EXPORT_MARKER`], a comment other players ignore. A scan skips
//! playlist files that carry it, so an export saved inside the Root Folder doesn't come
//! back as an imported copy of the Playlist it came from.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use super::entries::rows;
use super::{FolderId, Kind, PlaylistError, PlaylistId, playlist_parent, playlists_in, siblings};
use crate::library::Library;
use crate::library::songs::{SongRow, absolute_path};

/// The comment line that marks a playlist file this app exported.
pub const EXPORT_MARKER: &str = "# Exported by OpenTransorma";

/// The `.m3u8` text for `songs` (Songs of a Library whose Root Folder is `root`), for a
/// file saved in `base_dir`.
pub fn m3u8(songs: &[SongRow], root: &Path, base_dir: &Path) -> String {
    let mut out = format!("#EXTM3U\n{EXPORT_MARKER}\n");
    for song in songs {
        let seconds = song.duration_ms.map_or(-1, |ms| (ms.max(0) + 500) / 1000);
        let title = song
            .title
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| {
                let name = song.rel_path.rsplit('/').next().unwrap_or(&song.rel_path);
                name.rsplit_once('.').map_or(name, |(stem, _)| stem)
            });
        let label = match song.artist.as_deref().filter(|a| !a.trim().is_empty()) {
            Some(artist) => format!("{artist} - {title}"),
            None => title.to_owned(),
        };
        let label = label.replace(['\r', '\n'], " ");
        let path = relative_path(base_dir, &absolute_path(root, &song.rel_path));
        out.push_str(&format!("#EXTINF:{seconds},{label}\n{path}\n"));
    }
    out
}

/// `target` relative to the folder `base`, `/`-separated; `target` itself (as written
/// by the OS) if they share no root.
pub fn relative_path(base: &Path, target: &Path) -> String {
    let base: Vec<Component> = base.components().collect();
    let to: Vec<Component> = target.components().collect();
    let common = base.iter().zip(&to).take_while(|(a, b)| a == b).count();
    // Different drives (or a relative `base`) share nothing.
    if common == 0 {
        return target.display().to_string();
    }
    let mut parts: Vec<String> = Vec::new();
    for _ in common..base.len() {
        parts.push("..".to_owned());
    }
    for c in &to[common..] {
        parts.push(c.as_os_str().to_string_lossy().into_owned());
    }
    parts.join("/")
}

/// The folder `file` is saved in, as the OS spells it (so it lines up with the
/// canonical Root Folder).
fn base_dir(file: &Path) -> PathBuf {
    let dir = file.parent().unwrap_or(Path::new("."));
    dir.canonicalize().unwrap_or_else(|_| dir.to_owned())
}

fn write(path: &Path, text: &str) -> Result<(), PlaylistError> {
    std::fs::write(path, text).map_err(|source| PlaylistError::Io {
        path: path.to_owned(),
        source,
    })
}

/// Writes a Playlist, in hand order, to `file`.
pub fn export_playlist(
    library: &Library,
    id: PlaylistId,
    file: &Path,
) -> Result<(), PlaylistError> {
    playlist_parent(library.conn(), id)?;
    let songs = rows(library.conn(), id)?;
    write(file, &m3u8(&songs, library.root_folder(), &base_dir(file)))
}

/// Every Song of the Playlists inside `folder` (subfolders included) in sidebar order;
/// a Song in several of them only once, at its first appearance, unless
/// `keep_duplicates`.
pub(super) fn folder_songs(
    library: &Library,
    folder: FolderId,
    keep_duplicates: bool,
) -> Result<Vec<SongRow>, PlaylistError> {
    let conn = library.conn();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for playlist in playlists_in(conn, folder)? {
        for song in rows(conn, playlist)? {
            if keep_duplicates || seen.insert(song.id) {
                out.push(song);
            }
        }
    }
    Ok(out)
}

/// **One combined playlist:** every Playlist inside `folder`, in sidebar order, as one
/// file. Duplicates are removed unless `keep_duplicates`.
pub fn export_folder_combined(
    library: &Library,
    folder: FolderId,
    file: &Path,
    keep_duplicates: bool,
) -> Result<(), PlaylistError> {
    let songs = folder_songs(library, folder, keep_duplicates)?;
    write(file, &m3u8(&songs, library.root_folder(), &base_dir(file)))
}

/// A file or folder name made from a Playlist or folder name: characters no OS allows
/// become `_`.
fn file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches('.').trim_end();
    if cleaned.is_empty() {
        "Untitled".to_owned()
    } else {
        cleaned.to_owned()
    }
}

/// `name`, or `name (2)`, `name (3)`, … : the first one `taken` doesn't hold
/// (case-insensitively, as on macOS and Windows).
fn unique(name: &str, extension: &str, taken: &mut HashSet<String>) -> String {
    let mut n = 1;
    loop {
        let candidate = if n == 1 {
            format!("{name}{extension}")
        } else {
            format!("{name} ({n}){extension}")
        };
        if taken.insert(candidate.to_lowercase()) {
            return candidate;
        }
        n += 1;
    }
}

/// **One file per Playlist:** writes `folder` as a new folder inside `dest` (named
/// after it, or `name (2)` … if that exists), one `.m3u8` per Playlist, with
/// subfolders mirroring the folder tree. Returns the folder written.
pub fn export_folder_files(
    library: &Library,
    folder: FolderId,
    dest: &Path,
) -> Result<PathBuf, PlaylistError> {
    let conn = library.conn();
    let name: String = conn
        .query_row(
            "SELECT name FROM playlist_folder WHERE id = ?1",
            [folder.0.as_bytes()],
            |r| r.get(0),
        )
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => PlaylistError::NoFolder,
            e => e.into(),
        })?;
    let io = |path: &Path| {
        let path = path.to_owned();
        move |source| PlaylistError::Io { path, source }
    };
    let dest = dest.canonicalize().map_err(io(dest))?;
    let mut taken: HashSet<String> = std::fs::read_dir(&dest)
        .map_err(io(&dest))?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_lowercase())
        .collect();
    let top = dest.join(unique(&file_name(&name), "", &mut taken));

    fn write_folder(library: &Library, folder: FolderId, dir: &Path) -> Result<(), PlaylistError> {
        let conn = library.conn();
        std::fs::create_dir(dir).map_err(|source| PlaylistError::Io {
            path: dir.to_owned(),
            source,
        })?;
        let mut taken = HashSet::new();
        for sub in siblings(conn, Kind::Folder, Some(folder))? {
            let name: String = conn.query_row(
                "SELECT name FROM playlist_folder WHERE id = ?1",
                [sub.as_bytes()],
                |r| r.get(0),
            )?;
            let sub_dir = dir.join(unique(&file_name(&name), "", &mut taken));
            write_folder(library, FolderId(sub), &sub_dir)?;
        }
        for playlist in siblings(conn, Kind::Playlist, Some(folder))? {
            let id = PlaylistId(playlist);
            let name: String = conn.query_row(
                "SELECT name FROM playlist WHERE id = ?1",
                [playlist.as_bytes()],
                |r| r.get(0),
            )?;
            let file = dir.join(unique(&file_name(&name), ".m3u8", &mut taken));
            let songs = rows(conn, id)?;
            write(&file, &m3u8(&songs, library.root_folder(), dir))?;
        }
        Ok(())
    }
    write_folder(library, folder, &top)?;
    Ok(top)
}
