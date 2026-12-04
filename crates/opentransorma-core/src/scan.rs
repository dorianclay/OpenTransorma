//! Tracer-bullet scan: walk a folder and read each audio file's title and artist.
//!
//! Throwaway-grade. The real scanner (docs/spec/scanning.md) replaces this.

use std::path::{Path, PathBuf};

use lofty::prelude::*;
use serde::Serialize;

/// File extensions treated as audio.
const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "mp4", "aac", "flac", "ogg", "oga", "opus", "wav", "aif", "aiff",
];

/// One audio file found by [`list_songs`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SongEntry {
    pub path: PathBuf,
    pub title: String,
    pub artist: Option<String>,
    /// The file is a cloud placeholder: its tags weren't read, to avoid downloading it.
    pub cloud_only: bool,
}

/// Walks `root` recursively and lists its audio files, sorted by path.
///
/// Hidden files and folders are skipped and symlinks aren't followed. A file whose
/// tags can't be read is still listed, titled by its file name.
pub fn list_songs(root: &Path) -> std::io::Result<Vec<SongEntry>> {
    let mut paths = Vec::new();
    walk(root, &mut paths)?;
    paths.sort();
    Ok(paths.into_iter().map(read_entry).collect())
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let file_type = entry.file_type()?;
        let path = entry.path();
        if file_type.is_dir() {
            // An unreadable subfolder shouldn't stop the whole walk.
            let _ = walk(&path, out);
        } else if file_type.is_file() && is_audio(&path) {
            out.push(path);
        }
    }
    Ok(())
}

fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

fn read_entry(path: PathBuf) -> SongEntry {
    let fallback_title = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cloud_only = is_cloud_only(&path);
    let (title, artist) = if cloud_only {
        (None, None)
    } else {
        read_title_artist(&path)
    };
    SongEntry {
        title: title.unwrap_or(fallback_title),
        artist,
        cloud_only,
        path,
    }
}

fn read_title_artist(path: &Path) -> (Option<String>, Option<String>) {
    let Ok(file) = lofty::read_from_path(path) else {
        return (None, None);
    };
    let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) else {
        return (None, None);
    };
    let clean = |v: Option<std::borrow::Cow<'_, str>>| {
        v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
    };
    (clean(tag.title()), clean(tag.artist()))
}

/// True if the file is a cloud placeholder whose content isn't on disk.
/// Reading such a file would download it (docs/spec/scanning.md).
fn is_cloud_only(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt;
        const SF_DATALESS: u32 = 0x4000_0000;
        meta.st_flags() & SF_DATALESS != 0
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
        const FILE_ATTRIBUTE_OFFLINE: u32 = 0x0000_1000;
        meta.file_attributes() & (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_OFFLINE)
            != 0
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = meta;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_audio_files_recursively_and_skips_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("Artist/Album")).unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::write(root.join("Artist/Album/01 Song.MP3"), b"not really audio").unwrap();
        std::fs::write(root.join("Artist/Album/cover.jpg"), b"").unwrap();
        std::fs::write(root.join(".hidden/secret.flac"), b"").unwrap();
        std::fs::write(root.join("loose.flac"), b"").unwrap();

        let songs = list_songs(root).unwrap();

        let titles: Vec<_> = songs.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["01 Song", "loose"]);
        assert!(songs.iter().all(|s| s.artist.is_none() && !s.cloud_only));
    }

    #[test]
    fn reads_title_and_artist_from_tags() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        crate::playback::test_support::write_wav(&path, 44_100, 1, 0.1);
        let mut file = lofty::read_from_path(&path).unwrap();
        let tag_type = file.primary_tag_type();
        file.insert_tag(lofty::tag::Tag::new(tag_type));
        let tag = file.primary_tag_mut().unwrap();
        tag.set_title("A Title".into());
        tag.set_artist("An Artist".into());
        file.save_to_path(&path, lofty::config::WriteOptions::default())
            .unwrap();

        let songs = list_songs(dir.path()).unwrap();

        assert_eq!(songs.len(), 1);
        assert_eq!(songs[0].title, "A Title");
        assert_eq!(songs[0].artist.as_deref(), Some("An Artist"));
    }
}
