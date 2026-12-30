//! The fast walk: a metadata-only pass over a Root Folder (docs/spec/scanning.md,
//! "First scan", step 1).
//!
//! It lists directories and reads metadata only (`getattrlistbulk` on macOS,
//! `readdir` + `lstat` elsewhere, directory enumeration on Windows). It never reads a
//! file's contents, so it never downloads a cloud-only file.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::rules::{self, FileKind};

/// A file's ID on this device: the inode on macOS and Linux, the NTFS file index on
/// Windows. File IDs differ between devices, so they are stored per device
/// (`song_file_id`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileId(Vec<u8>);

impl FileId {
    // Linux IDs also carry the birth time (see `platform_bits`).
    #[cfg(any(target_os = "macos", windows, test))]
    pub(crate) fn from_u64(id: u64) -> Self {
        Self(id.to_be_bytes().to_vec())
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// One audio or playlist file found by [`walk`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundFile {
    /// Relative to the Root Folder, with forward slashes, as stored on disk.
    pub rel_path: String,
    pub kind: FileKind,
    pub size: u64,
    /// Modified time, Unix milliseconds.
    pub mtime_ms: i64,
    /// `None` only if the OS wouldn't give one (see [`FileId`]).
    pub file_id: Option<FileId>,
    /// The file's contents are only in the cloud; reading it would download it.
    pub cloud_only: bool,
}

/// Something the walk couldn't look at. The rest of the walk carries on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WalkProblem {
    pub path: PathBuf,
    pub message: String,
}

/// Everything a walk found, sorted by `rel_path`.
#[derive(Debug, Default)]
pub struct Walk {
    pub files: Vec<FoundFile>,
    pub problems: Vec<WalkProblem>,
}

/// What a directory listing says about one entry. Never follows symlinks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RawEntry {
    pub name: OsString,
    pub kind: EntryKind,
    pub size: u64,
    pub mtime_ms: i64,
    pub file_id: Option<FileId>,
    /// Hidden by an OS flag (macOS `UF_HIDDEN`, Windows hidden or system attribute).
    pub hidden: bool,
    pub cloud_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EntryKind {
    File,
    Dir,
    Symlink,
    Other,
}

/// One directory's entries, plus entries the OS couldn't describe.
#[derive(Debug, Default)]
pub(super) struct Listing {
    pub entries: Vec<RawEntry>,
    pub problems: Vec<(OsString, io::Error)>,
}

/// Walks `root` and lists its audio and playlist files, reading metadata only.
///
/// Applies the scan rules: hidden files and folders, `.opentransorma/` and packages
/// are skipped, and symlinks are not followed. A folder that can't be listed is
/// reported in [`Walk::problems`]; only an unlistable `root` is an error.
pub fn walk(root: &Path) -> io::Result<Walk> {
    let mut out = Walk::default();
    let mut stack = vec![(root.to_owned(), String::new())];
    while let Some((dir, rel_dir)) = stack.pop() {
        let listing = match list_dir(&dir) {
            Ok(listing) => listing,
            Err(e) if rel_dir.is_empty() => return Err(e),
            Err(e) => {
                out.problems.push(problem(dir, &e));
                continue;
            }
        };
        for (name, e) in listing.problems {
            out.problems.push(problem(dir.join(name), &e));
        }
        for entry in listing.entries {
            let Some(name) = entry.name.to_str() else {
                out.problems.push(WalkProblem {
                    path: dir.join(&entry.name),
                    message: "the name isn't valid Unicode".to_owned(),
                });
                continue;
            };
            if rules::is_hidden_name(name) || entry.hidden {
                continue;
            }
            let rel_path = if rel_dir.is_empty() {
                name.to_owned()
            } else {
                format!("{rel_dir}/{name}")
            };
            match entry.kind {
                EntryKind::Dir if !rules::is_package(name) => {
                    stack.push((dir.join(name), rel_path));
                }
                EntryKind::File => {
                    let Some(kind) = rules::classify_file(name) else {
                        continue;
                    };
                    let file_id = entry.file_id.or_else(|| file_id_by_path(&dir.join(name)));
                    out.files.push(FoundFile {
                        rel_path,
                        kind,
                        size: entry.size,
                        mtime_ms: entry.mtime_ms,
                        file_id,
                        cloud_only: entry.cloud_only,
                    });
                }
                EntryKind::Dir | EntryKind::Symlink | EntryKind::Other => {}
            }
        }
    }
    out.files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    Ok(out)
}

fn problem(path: PathBuf, e: &io::Error) -> WalkProblem {
    WalkProblem {
        path,
        message: e.to_string(),
    }
}

/// Lists one directory.
///
/// On macOS a listing that is refused because this thread may not download (see
/// [`super::cloud`]) is retried with folder listings allowed: listing a cloud-only
/// folder fetches its names, never a file's contents.
fn list_dir(dir: &Path) -> io::Result<Listing> {
    #[cfg(target_os = "macos")]
    {
        match super::macos::list_dir(dir) {
            Err(e) if super::cloud::is_download_refused(&e) => {
                super::cloud::with_folder_listing_allowed(|| super::macos::list_dir(dir))
            }
            Err(e) if e.raw_os_error() == Some(libc::ENOTSUP) => list_dir_portable(dir),
            other => other,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        list_dir_portable(dir)
    }
}

/// `readdir` + `lstat` (enumeration data only on Windows: no file is opened).
pub(super) fn list_dir_portable(dir: &Path) -> io::Result<Listing> {
    let mut listing = Listing::default();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        // DirEntry::metadata doesn't follow symlinks.
        match entry.metadata() {
            Ok(meta) => listing.entries.push(raw_entry(entry.file_name(), &meta)),
            Err(e) => listing.problems.push((entry.file_name(), e)),
        }
    }
    Ok(listing)
}

fn raw_entry(name: OsString, meta: &std::fs::Metadata) -> RawEntry {
    let file_type = meta.file_type();
    let kind = if file_type.is_symlink() {
        EntryKind::Symlink
    } else if file_type.is_dir() {
        EntryKind::Dir
    } else if file_type.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    };
    let mtime_ms = meta.modified().map(system_time_ms).unwrap_or(0);
    let (file_id, hidden, cloud_only) = platform_bits(meta);
    RawEntry {
        name,
        kind,
        size: meta.len(),
        mtime_ms,
        file_id,
        hidden,
        cloud_only,
    }
}

pub(super) fn system_time_ms(t: std::time::SystemTime) -> i64 {
    match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

/// Whether the file at `path` is cloud-only now, by its flags alone: it isn't read, so
/// nothing is downloaded.
pub(crate) fn is_cloud_only(path: &Path) -> io::Result<bool> {
    let (_, _, cloud_only) = platform_bits(&std::fs::metadata(path)?);
    Ok(cloud_only)
}

/// File ID, OS hidden flag and cloud-only flag from `lstat`-style metadata.
#[cfg(target_os = "macos")]
fn platform_bits(meta: &std::fs::Metadata) -> (Option<FileId>, bool, bool) {
    use std::os::macos::fs::MetadataExt;
    let flags = meta.st_flags();
    (
        Some(FileId::from_u64(meta.st_ino())),
        flags & super::macos::UF_HIDDEN != 0,
        super::macos::is_dataless(flags),
    )
}

#[cfg(windows)]
fn platform_bits(meta: &std::fs::Metadata) -> (Option<FileId>, bool, bool) {
    use std::os::windows::fs::MetadataExt;
    let attrs = meta.file_attributes();
    (
        None,
        super::windows::is_hidden(attrs),
        super::windows::is_cloud_only(attrs),
    )
}

/// Linux and other Unixes are treated as having no cloud-only files.
///
/// The file ID is the inode number plus the file's birth time: Linux filesystems
/// (ext4 especially) hand a deleted file's inode number to the next new file at once,
/// so the inode alone would match a new file to a deleted Song. Without a birth time
/// the file has no ID, and the other matching rules apply.
#[cfg(all(unix, not(target_os = "macos")))]
fn platform_bits(meta: &std::fs::Metadata) -> (Option<FileId>, bool, bool) {
    use std::os::unix::fs::MetadataExt;
    let id = meta
        .created()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|born| {
            let mut id = meta.ino().to_be_bytes().to_vec();
            id.extend_from_slice(&born.as_nanos().to_be_bytes());
            FileId(id)
        });
    (id, false, false)
}

/// What one path inside the Root Folder is now, by `lstat` alone: no file is read, so
/// nothing is downloaded. Used to re-check a single path the file watcher reported.
#[derive(Debug)]
pub(super) enum Stat {
    /// An audio or playlist file, as the walk would list it.
    File(FoundFile),
    /// A folder the walk would enter.
    Folder,
    /// Nothing there any more.
    Gone,
    /// Something the walk skips: hidden, a package, a symlink, another kind of file.
    Skipped,
}

/// Looks at `rel_path` (root-relative, `/`-separated) the way [`walk`] would.
pub(super) fn stat(root: &Path, rel_path: &str) -> io::Result<Stat> {
    let path = super::read_tags::absolute(root, rel_path);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Stat::Gone),
        Err(e) => return Err(e),
    };
    let name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    let entry = raw_entry(name.into(), &meta);
    if entry.hidden || rules::is_hidden_name(name) {
        return Ok(Stat::Skipped);
    }
    Ok(match entry.kind {
        EntryKind::Dir if !rules::is_package(name) => Stat::Folder,
        EntryKind::File => match rules::classify_file(name) {
            Some(kind) => Stat::File(FoundFile {
                rel_path: rel_path.to_owned(),
                kind,
                size: entry.size,
                mtime_ms: entry.mtime_ms,
                file_id: entry.file_id.or_else(|| file_id_by_path(&path)),
                cloud_only: entry.cloud_only,
            }),
            None => Stat::Skipped,
        },
        EntryKind::Dir | EntryKind::Symlink | EntryKind::Other => Stat::Skipped,
    })
}

/// File IDs that directory listings don't carry (Windows) are read per file.
fn file_id_by_path(path: &Path) -> Option<FileId> {
    #[cfg(windows)]
    {
        super::windows::file_id(path).ok()
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn touch(root: &Path, rel: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }

    fn rel_paths(walk: &Walk) -> Vec<&str> {
        walk.files.iter().map(|f| f.rel_path.as_str()).collect()
    }

    #[test]
    fn lists_audio_and_playlists_with_root_relative_forward_slash_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        touch(root, "Artist/Album/01 Song.MP3");
        touch(root, "Artist/Album/cover.jpg");
        touch(root, "Artist/Album/02 Song.flac");
        touch(root, "Mix.m3u8");
        touch(root, "loose.opus");

        let walk = walk(root).unwrap();

        assert_eq!(
            rel_paths(&walk),
            [
                "Artist/Album/01 Song.MP3",
                "Artist/Album/02 Song.flac",
                "Mix.m3u8",
                "loose.opus"
            ]
        );
        assert_eq!(walk.files[2].kind, FileKind::Playlist);
        assert!(walk.problems.is_empty());
    }

    #[test]
    fn skips_hidden_files_and_folders_the_library_folder_and_packages() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        touch(root, "kept.mp3");
        touch(root, ".hidden.mp3");
        touch(root, ".hidden/inside.mp3");
        touch(root, ".opentransorma/stray.mp3");
        touch(root, "Album/._kept.mp3");
        touch(root, "Downloads/Song.movpkg/data/audio.m4a");
        touch(root, "Tools/Player.app/Contents/Resources/chime.aiff");

        let walk = walk(root).unwrap();

        assert_eq!(rel_paths(&walk), ["kept.mp3"]);
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let outside = dir.path().join("outside");
        touch(&root, "real.mp3");
        touch(&outside, "elsewhere.mp3");
        std::os::unix::fs::symlink(&outside, root.join("linked-folder")).unwrap();
        std::os::unix::fs::symlink(root.join("real.mp3"), root.join("linked.mp3")).unwrap();

        let walk = walk(&root).unwrap();

        assert_eq!(rel_paths(&walk), ["real.mp3"]);
    }

    #[test]
    fn records_size_mtime_and_a_file_id_without_cloud_flags_for_local_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        std::fs::write(&path, vec![0u8; 1234]).unwrap();
        let mtime = std::time::UNIX_EPOCH + std::time::Duration::from_millis(1_700_000_000_123);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(mtime)
            .unwrap();

        let walk = walk(dir.path()).unwrap();

        let f = &walk.files[0];
        assert_eq!(f.size, 1234);
        assert_eq!(f.mtime_ms, 1_700_000_000_123);
        assert!(!f.cloud_only);
        assert!(
            f.file_id
                .as_ref()
                .is_some_and(|id| !id.as_bytes().is_empty())
        );
    }

    #[test]
    fn a_missing_root_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(walk(&dir.path().join("nope")).is_err());
    }

    #[test]
    fn walking_reads_no_file_contents() {
        // Access times aren't reliable on every mount, so check by making every audio
        // file unreadable: a walk that tried to read one would report a problem.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = tempfile::tempdir().unwrap();
            touch(dir.path(), "Album/locked.flac");
            let path = dir.path().join("Album/locked.flac");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();

            let walk = walk(dir.path()).unwrap();

            assert_eq!(rel_paths(&walk), ["Album/locked.flac"]);
            assert!(walk.problems.is_empty());
        }
    }
}
