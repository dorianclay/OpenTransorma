//! Turning a playlist entry into a Song (docs/spec/scanning.md, "Playlist import").
//!
//! An entry is a relative path (resolved against the playlist file's folder), an
//! absolute path (macOS/Linux `/…`, Windows `C:\…` or `\\server\share\…`) or a
//! `file://` URL (percent-decoded). Backslashes are read as folder separators. Other
//! URLs (`http://…`) never resolve.
//!
//! **`#…` suffixes:** players such as Serato and Traktor append `#0` and the like to
//! paths. A `#` can also be part of a real file name, so the entry is tried as written
//! first, then with everything from each `#` stripped, last `#` first. In a URL, `#`
//! always starts the fragment (a literal `#` would be `%23`), so it is stripped.
//!
//! **Absolute paths:** mapped to a root-relative path by removing this device's Root
//! Folder from the front. A playlist written on another device names the Root Folder
//! where it is there (`C:\Users\me\Music\…` for a Root Folder called `Music`), so the
//! part after any folder with the Root Folder's name is tried too.
//!
//! **Matching paths to Songs:** exactly first, then after Unicode normalization (NFC),
//! because macOS file names are often NFD and other tools write NFC; then, as a last
//! resort and only if exactly one Song matches, ignoring case, as the default macOS and
//! Windows file systems do.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use unicode_normalization::UnicodeNormalization;

/// The Library's Songs by root-relative path.
#[derive(Debug, Default)]
pub(crate) struct SongIndex {
    exact: HashMap<String, Vec<u8>>,
    nfc: HashMap<String, Vec<u8>>,
    /// `None` when several Songs differ only in case.
    folded: HashMap<String, Option<Vec<u8>>>,
}

impl SongIndex {
    /// Adds a Song. When several Songs share a path, the first one added wins.
    pub(crate) fn insert(&mut self, rel_path: &str, song_id: Vec<u8>) {
        if self.exact.contains_key(rel_path) {
            return;
        }
        self.exact.insert(rel_path.to_owned(), song_id.clone());
        let nfc = nfc(rel_path);
        self.nfc
            .entry(nfc.clone())
            .or_insert_with(|| song_id.clone());
        match self.folded.entry(nfc.to_lowercase()) {
            Entry::Vacant(e) => {
                e.insert(Some(song_id));
            }
            Entry::Occupied(mut e) => {
                e.insert(None);
            }
        }
    }

    /// The Song at `rel_path`, if any.
    pub(crate) fn get(&self, rel_path: &str) -> Option<&[u8]> {
        if let Some(id) = self.exact.get(rel_path) {
            return Some(id);
        }
        let nfc = nfc(rel_path);
        if let Some(id) = self.nfc.get(&nfc) {
            return Some(id);
        }
        self.folded.get(&nfc.to_lowercase())?.as_deref()
    }
}

/// Where entries are resolved from.
#[derive(Debug)]
pub(crate) struct Context {
    /// The playlist file's folder, relative to the Root Folder, as components.
    playlist_dir: Vec<String>,
    /// This device's Root Folder, as path components (no drive or UNC prefix).
    root: Vec<String>,
}

impl Context {
    /// `playlist_rel_path` is the playlist file's root-relative path (forward slashes);
    /// `root_folder` is this device's Root Folder.
    pub(crate) fn new(playlist_rel_path: &str, root_folder: &std::path::Path) -> Self {
        let mut playlist_dir: Vec<String> =
            playlist_rel_path.split('/').map(str::to_owned).collect();
        playlist_dir.pop();
        let root = root_folder.to_string_lossy().replace('\\', "/");
        Self {
            playlist_dir,
            root: absolute_components(&root)
                .into_iter()
                .map(str::to_owned)
                .collect(),
        }
    }

    /// The Song an entry points at, or `None` if it can't be resolved.
    pub(crate) fn resolve<'a>(&self, entry: &str, songs: &'a SongIndex) -> Option<&'a [u8]> {
        self.candidates(entry)
            .into_iter()
            .find_map(|rel_path| songs.get(&rel_path))
    }

    /// Root-relative paths the entry may mean, most literal first.
    fn candidates(&self, entry: &str) -> Vec<String> {
        let mut out = Vec::new();
        match scheme(entry) {
            Some(scheme) if scheme.eq_ignore_ascii_case("file") => {
                if let Some(path) = file_url_path(&entry[scheme.len() + 1..]) {
                    self.rel_paths(&path, &mut out);
                }
            }
            // `http://…` and the like. ("Artist: Live.mp3" is a file name, not a URL.)
            Some(scheme) if entry[scheme.len() + 1..].starts_with("//") => {}
            _ => {
                self.rel_paths(entry, &mut out);
                for (i, _) in entry.rmatch_indices('#') {
                    self.rel_paths(entry[..i].trim_end(), &mut out);
                }
            }
        }
        out
    }

    /// Adds the root-relative paths a plain path may mean.
    fn rel_paths(&self, path: &str, out: &mut Vec<String>) {
        let path = path.replace('\\', "/");
        if path.is_empty() {
            return;
        }
        if is_absolute(&path) {
            let parts = absolute_components(&path);
            let mut push = |rest: &[&str]| {
                if !rest.is_empty() {
                    let rel = rest.join("/");
                    if !out.contains(&rel) {
                        out.push(rel);
                    }
                }
            };
            if parts.len() > self.root.len()
                && parts.iter().zip(&self.root).all(|(a, b)| same_name(a, b))
            {
                push(&parts[self.root.len()..]);
            }
            if let Some(root_name) = self.root.last() {
                for (i, part) in parts.iter().enumerate() {
                    if same_name(part, root_name) {
                        push(&parts[i + 1..]);
                    }
                }
            }
        } else {
            let mut parts: Vec<&str> = self.playlist_dir.iter().map(String::as_str).collect();
            for part in path.split('/') {
                match part {
                    "" | "." => {}
                    // Outside the Root Folder: no Song can be there.
                    ".." if parts.pop().is_none() => return,
                    ".." => {}
                    _ => parts.push(part),
                }
            }
            if !parts.is_empty() {
                let rel = parts.join("/");
                if !out.contains(&rel) {
                    out.push(rel);
                }
            }
        }
    }
}

fn nfc(s: &str) -> String {
    s.nfc().collect()
}

fn same_name(a: &str, b: &str) -> bool {
    a == b || nfc(a).to_lowercase() == nfc(b).to_lowercase()
}

/// The URL scheme of an entry, if it is a URL. A single letter before `:` is a Windows
/// drive, not a scheme.
fn scheme(entry: &str) -> Option<&str> {
    let (scheme, _) = entry.split_once(':')?;
    let mut chars = scheme.chars();
    let valid = scheme.len() >= 2
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    valid.then_some(scheme)
}

/// The decoded path of a `file:` URL (given without its `file:`), with any fragment
/// and query removed. `file://host/share/x` becomes the UNC path `//host/share/x`, and
/// `file:///C:/x` becomes `C:/x`.
fn file_url_path(rest: &str) -> Option<String> {
    let rest = rest.split(['#', '?']).next().unwrap_or_default();
    let path = match rest.strip_prefix("//") {
        Some(after) => {
            let (host, path) = after.split_at(after.find('/').unwrap_or(after.len()));
            if host.is_empty() || host.eq_ignore_ascii_case("localhost") {
                path.to_owned()
            } else {
                format!("//{host}{path}")
            }
        }
        None => rest.to_owned(),
    };
    let decoded = percent_encoding::percent_decode_str(&path)
        .decode_utf8_lossy()
        .into_owned();
    // "/C:/Music/x.mp3" → "C:/Music/x.mp3"
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && is_drive(&decoded[1..]) {
        return Some(decoded[1..].to_owned());
    }
    Some(decoded)
}

/// `C:` or `C:/…`.
fn is_drive(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'/')
}

fn is_absolute(path: &str) -> bool {
    path.starts_with('/') || is_drive(path)
}

/// The folder and file names of an absolute path (forward slashes), without the drive
/// (`C:`) or Windows prefixes (`//?/`, `//?/UNC/`, `//./`).
fn absolute_components(path: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    if path.starts_with("//") && matches!(parts.first(), Some(&"?" | &".")) {
        parts.remove(0);
        if parts.first().is_some_and(|p| p.eq_ignore_ascii_case("UNC")) {
            parts.remove(0);
        }
    }
    if parts.first().is_some_and(|p| is_drive(p)) {
        parts.remove(0);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn index(paths: &[&str]) -> SongIndex {
        let mut index = SongIndex::default();
        for (i, path) in paths.iter().enumerate() {
            index.insert(path, vec![u8::try_from(i).unwrap()]);
        }
        index
    }

    fn resolve(playlist: &str, root: &str, entry: &str, songs: &SongIndex) -> Option<u8> {
        Context::new(playlist, Path::new(root))
            .resolve(entry, songs)
            .map(|id| id[0])
    }

    #[test]
    fn relative_entries_resolve_against_the_playlist_files_folder() {
        let songs = index(&["Lists/a.mp3", "Artist/b.mp3", "c.mp3"]);
        let r = |e| resolve("Lists/mix.m3u", "/Users/x/Music", e, &songs);
        assert_eq!(r("a.mp3"), Some(0));
        assert_eq!(r("./a.mp3"), Some(0));
        assert_eq!(r("../Artist/b.mp3"), Some(1));
        assert_eq!(r("..\\Artist\\b.mp3"), Some(1));
        assert_eq!(r("../c.mp3"), Some(2));
        assert_eq!(r("../../c.mp3"), None, "outside the Root Folder");
        assert_eq!(r("b.mp3"), None);
    }

    #[test]
    fn hash_suffixes_are_stripped_but_hashes_in_names_are_kept() {
        let songs = index(&["a.mp3", "Track #1.mp3", "b #2.mp3"]);
        let r = |e| resolve("mix.m3u", "/Music", e, &songs);
        assert_eq!(r("a.mp3#0"), Some(0));
        assert_eq!(r("a.mp3 #0"), Some(0));
        assert_eq!(r("Track #1.mp3"), Some(1));
        assert_eq!(r("Track #1.mp3#0"), Some(1));
        assert_eq!(r("b #2.mp3#t=10#x"), Some(2));
    }

    #[test]
    fn absolute_paths_inside_the_root_folder_are_mapped() {
        let songs = index(&["Artist/a.mp3", "Music/b.mp3"]);
        let r = |e| resolve("mix.m3u", "/Users/x/Music", e, &songs);
        assert_eq!(r("/Users/x/Music/Artist/a.mp3"), Some(0));
        assert_eq!(r("/Users/x/Music/Music/b.mp3"), Some(1));
        // Written on another device where the Root Folder is somewhere else.
        assert_eq!(r("C:\\Users\\me\\Music\\Artist\\a.mp3#0"), Some(0));
        assert_eq!(r("D:/Music/Artist/a.mp3"), Some(0));
        assert_eq!(r("\\\\nas\\share\\Music\\Artist\\a.mp3"), Some(0));
        assert_eq!(r("/Volumes/Other/Artist/a.mp3"), None);
    }

    #[test]
    fn a_windows_root_folder_with_a_verbatim_prefix() {
        let songs = index(&["Artist/a.mp3"]);
        let r = |e| resolve("mix.m3u", "\\\\?\\C:\\Users\\me\\Tunes", e, &songs);
        assert_eq!(r("C:\\Users\\me\\Tunes\\Artist\\a.mp3"), Some(0));
        assert_eq!(r("file:///C:/Users/me/Tunes/Artist/a.mp3"), Some(0));
    }

    #[test]
    fn file_urls_are_percent_decoded() {
        let songs = index(&["My Artist/Café #1.mp3"]);
        let r = |e| resolve("mix.m3u", "/Users/x/Music", e, &songs);
        assert_eq!(
            r("file:///Users/x/Music/My%20Artist/Caf%C3%A9%20%231.mp3#0"),
            Some(0)
        );
        assert_eq!(
            r("FILE://localhost/Users/x/Music/My%20Artist/Caf%C3%A9%20%231.mp3"),
            Some(0)
        );
        assert_eq!(r("https://example.com/My%20Artist/a.mp3"), None);
    }

    #[test]
    fn a_colon_in_a_file_name_is_not_a_url() {
        let songs = index(&["Artist: Live.mp3"]);
        assert_eq!(
            resolve("mix.m3u", "/Music", "Artist: Live.mp3#0", &songs),
            Some(0)
        );
    }

    #[test]
    fn unicode_normalization_and_case_are_ignored() {
        let nfd = "Cafe\u{301}/Ame\u{301}lie.flac";
        let songs = index(&[nfd, "UPPER/Song.mp3"]);
        let r = |e| resolve("mix.m3u", "/Music", e, &songs);
        assert_eq!(r("Café/Amélie.flac"), Some(0));
        assert_eq!(r(nfd), Some(0));
        assert_eq!(r("upper/song.MP3"), Some(1));
    }

    #[test]
    fn an_exact_match_beats_one_that_only_differs_in_case() {
        let songs = index(&["a/Song.mp3", "a/song.mp3"]);
        let r = |e| resolve("mix.m3u", "/Music", e, &songs);
        assert_eq!(r("a/song.mp3"), Some(1));
        assert_eq!(r("a/SONG.mp3"), None, "ambiguous");
    }
}
