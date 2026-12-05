//! Which files and folders a scan looks at (docs/spec/scanning.md, "What gets scanned").
//!
//! These rules look only at names; the walk adds what the filesystem says (symlinks,
//! hidden flags).

/// Audio files, by extension (compared case-insensitively).
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "mp4", "aac", "alac", "flac", "ogg", "oga", "opus", "wav", "aif", "aiff",
];

/// Playlist files, by extension (compared case-insensitively).
pub const PLAYLIST_EXTENSIONS: &[&str] = &["m3u", "m3u8"];

/// Folder extensions that mark a package: a folder that the OS shows as one file, such
/// as an offline Apple Music download (`.movpkg`) or an app. Their contents are never
/// the user's music, so the walk doesn't enter them. Applied on every OS, because
/// Root Folders are shared between Macs and PCs.
const PACKAGE_EXTENSIONS: &[&str] = &[
    "aaxplugin",
    "app",
    "band",
    "bundle",
    "component",
    "fcpbundle",
    "framework",
    "imovielibrary",
    "kext",
    "logicx",
    "movpkg",
    "musiclibrary",
    "photoslibrary",
    "plugin",
    "rtfd",
    "sparsebundle",
    "theater",
    "tvlibrary",
    "vst",
    "vst3",
];

/// What a file is to the scanner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    Audio,
    Playlist,
}

/// True for a hidden file or folder name: one starting with `.`. That covers
/// `.opentransorma/`, `.DS_Store`, AppleDouble `._*` files and `.Trash`.
///
/// OS-level hidden flags (macOS `UF_HIDDEN`, Windows hidden/system attributes) are
/// checked by the walk.
pub fn is_hidden_name(name: &str) -> bool {
    name.starts_with('.')
}

/// True if a folder with this name is a package the walk must not enter.
pub fn is_package(folder_name: &str) -> bool {
    extension(folder_name).is_some_and(|ext| {
        PACKAGE_EXTENSIONS
            .iter()
            .any(|p| p.eq_ignore_ascii_case(ext))
    })
}

/// What a (non-hidden) file is, or `None` if the scan ignores it.
pub fn classify_file(name: &str) -> Option<FileKind> {
    let ext = extension(name)?;
    if AUDIO_EXTENSIONS.iter().any(|a| a.eq_ignore_ascii_case(ext)) {
        Some(FileKind::Audio)
    } else if PLAYLIST_EXTENSIONS
        .iter()
        .any(|p| p.eq_ignore_ascii_case(ext))
    {
        Some(FileKind::Playlist)
    } else {
        None
    }
}

/// The text after the last `.`, if there is one and the name isn't only an extension.
fn extension(name: &str) -> Option<&str> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty() && !ext.is_empty()).then_some(ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spec_audio_extension_is_audio_in_any_case() {
        for ext in AUDIO_EXTENSIONS {
            assert_eq!(classify_file(&format!("a.{ext}")), Some(FileKind::Audio));
            assert_eq!(
                classify_file(&format!("a.{}", ext.to_uppercase())),
                Some(FileKind::Audio)
            );
        }
    }

    #[test]
    fn playlists_are_recognised() {
        assert_eq!(classify_file("Mix.m3u"), Some(FileKind::Playlist));
        assert_eq!(classify_file("Mix.M3U8"), Some(FileKind::Playlist));
    }

    #[test]
    fn other_files_are_ignored() {
        for name in [
            "cover.jpg",
            "notes.txt",
            "flac",
            "noextension",
            "song.mp3.part",
            "a.",
        ] {
            assert_eq!(classify_file(name), None, "{name}");
        }
    }

    #[test]
    fn hidden_names_include_the_library_folder() {
        assert!(is_hidden_name(".opentransorma"));
        assert!(is_hidden_name(".hidden"));
        assert!(is_hidden_name("._01 Song.mp3"));
        assert!(!is_hidden_name("Album"));
    }

    #[test]
    fn packages_are_recognised_by_folder_extension() {
        assert!(is_package("Song.movpkg"));
        assert!(is_package("Some.App"));
        assert!(is_package("Music Library.musiclibrary"));
        assert!(!is_package("Album"));
        assert!(!is_package("Vol. 2.5"));
        assert!(!is_package("Greatest Hits.flac"));
    }
}
