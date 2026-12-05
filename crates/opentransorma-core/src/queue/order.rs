//! Starting orders: the order a list of Songs is shown in, and so the order Play puts
//! them in the Queue (docs/spec/queue-and-playback.md, "Starting order").
//!
//! - **Album:** [`album_order`].
//! - **Artist:** [`artist_order`].
//! - **Folder:** [`folder_order`].
//! - **Genre, Style, Playlist, search results:** the order the page already shows
//!   (Playlist order, ranked order…). The Queue keeps whatever order it is given, so
//!   they need no comparator here.
//!
//! The views sort with these same comparators, so the Queue always matches what the
//! user was looking at.

use std::cmp::Ordering;

/// What the starting orders look at, borrowed from a Song.
#[derive(Debug, Clone, Copy, Default)]
pub struct SortInfo<'a> {
    /// Album title; `None` for Singles & Loose Tracks.
    pub album: Option<&'a str>,
    /// The Album's year.
    pub year: Option<i32>,
    pub disc_no: Option<u32>,
    pub track_no: Option<u32>,
    /// Path relative to the Root Folder, with `/` separators.
    pub rel_path: &'a str,
}

/// Album: disc and track order. A Song without a disc number counts as disc 1;
/// Songs without a track number come after the numbered ones on their disc, in file
/// order.
pub fn album_order(a: &SortInfo, b: &SortInfo) -> Ordering {
    let disc = |s: &SortInfo| s.disc_no.unwrap_or(1);
    let track = |s: &SortInfo| s.track_no.map_or((1, 0), |t| (0, t));
    disc(a)
        .cmp(&disc(b))
        .then_with(|| track(a).cmp(&track(b)))
        .then_with(|| folder_order(a, b))
}

/// Artist: their Albums oldest to newest, each in track order, then Singles & Loose
/// Tracks in file order. Albums without a year come after dated ones; Albums from the
/// same year are ordered by title.
pub fn artist_order(a: &SortInfo, b: &SortInfo) -> Ordering {
    match (a.album, b.album) {
        (Some(album_a), Some(album_b)) => {
            let year = |s: &SortInfo| s.year.map_or((1, 0), |y| (0, y));
            year(a)
                .cmp(&year(b))
                .then_with(|| caseless(album_a, album_b))
                .then_with(|| album_order(a, b))
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => folder_order(a, b),
    }
}

/// Folder: file order, folder by folder, names compared ignoring case and with
/// numbers in numeric order ("2 - …" before "10 - …").
pub fn folder_order(a: &SortInfo, b: &SortInfo) -> Ordering {
    let mut parts_a = a.rel_path.split('/');
    let mut parts_b = b.rel_path.split('/');
    loop {
        match (parts_a.next(), parts_b.next()) {
            (Some(x), Some(y)) => match natural(x, y) {
                Ordering::Equal => continue,
                other => return other,
            },
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return a.rel_path.cmp(b.rel_path),
        }
    }
}

fn lowercase(s: &str) -> impl Iterator<Item = char> + '_ {
    s.chars().flat_map(char::to_lowercase)
}

/// Compares ignoring case, with runs of ASCII digits compared as numbers.
fn natural(a: &str, b: &str) -> Ordering {
    let mut a = lowercase(a).peekable();
    let mut b = lowercase(b).peekable();
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let x = digits(&mut a);
                let y = digits(&mut b);
                let x = x.trim_start_matches('0');
                let y = y.trim_start_matches('0');
                match x.len().cmp(&y.len()).then_with(|| x.cmp(y)) {
                    Ordering::Equal => continue,
                    other => return other,
                }
            }
            (Some(x), Some(y)) => match x.cmp(&y) {
                Ordering::Equal => {
                    a.next();
                    b.next();
                }
                other => return other,
            },
        }
    }
}

fn digits(chars: &mut std::iter::Peekable<impl Iterator<Item = char>>) -> String {
    let mut run = String::new();
    while let Some(c) = chars.next_if(char::is_ascii_digit) {
        run.push(c);
    }
    run
}

fn caseless(a: &str, b: &str) -> Ordering {
    lowercase(a).cmp(lowercase(b)).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted<'a>(
        mut songs: Vec<SortInfo<'a>>,
        by: fn(&SortInfo, &SortInfo) -> Ordering,
    ) -> Vec<&'a str> {
        songs.sort_by(by);
        songs.iter().map(|s| s.rel_path).collect()
    }

    fn track(path: &str, disc: Option<u32>, track: Option<u32>) -> SortInfo<'_> {
        SortInfo {
            album: Some("Album"),
            disc_no: disc,
            track_no: track,
            rel_path: path,
            ..SortInfo::default()
        }
    }

    #[test]
    fn an_album_plays_in_disc_and_track_order() {
        let songs = vec![
            track("d2t1", Some(2), Some(1)),
            track("d1t10", Some(1), Some(10)),
            track("no-number", Some(1), None),
            track("d1t2", Some(1), Some(2)),
            track("no-disc-t1", None, Some(1)),
        ];
        assert_eq!(
            sorted(songs, album_order),
            ["no-disc-t1", "d1t2", "d1t10", "no-number", "d2t1"]
        );
    }

    #[test]
    fn an_artist_plays_albums_oldest_first_then_singles_and_loose_tracks() {
        let song = |path, album, year, track_no| SortInfo {
            album,
            year,
            track_no: Some(track_no),
            rel_path: path,
            ..SortInfo::default()
        };
        let songs = vec![
            song("loose-b", None, Some(1990), 1),
            song("new-2", Some("New"), Some(2020), 2),
            song("old-1", Some("Old"), Some(1999), 1),
            song("loose-a", None, None, 1),
            song("undated-1", Some("Undated"), None, 1),
            song("new-1", Some("New"), Some(2020), 1),
            song("old-2", Some("Old"), Some(1999), 2),
        ];
        assert_eq!(
            sorted(songs, artist_order),
            [
                "old-1",
                "old-2",
                "new-1",
                "new-2",
                "undated-1",
                "loose-a",
                "loose-b"
            ]
        );
    }

    #[test]
    fn folder_order_sorts_numbers_naturally() {
        let song = |path| SortInfo {
            rel_path: path,
            ..SortInfo::default()
        };
        let songs = vec![
            song("10 - Ten.flac"),
            song("2 - Two.flac"),
            song("Disc 10/1.flac"),
            song("Disc 2/1.flac"),
            song("03 - Three.flac"),
            song("1 - One.flac"),
        ];
        assert_eq!(
            sorted(songs, folder_order),
            [
                "1 - One.flac",
                "2 - Two.flac",
                "03 - Three.flac",
                "10 - Ten.flac",
                "Disc 2/1.flac",
                "Disc 10/1.flac",
            ]
        );
    }

    #[test]
    fn a_folder_plays_in_file_order() {
        let song = |path| SortInfo {
            rel_path: path,
            ..SortInfo::default()
        };
        let songs = vec![
            song("b/01.flac"),
            song("a/sub/01.flac"),
            song("A/02.flac"),
            song("a/01.flac"),
            song("a.flac"),
        ];
        assert_eq!(
            sorted(songs, folder_order),
            [
                "a/01.flac",
                "A/02.flac",
                "a/sub/01.flac",
                "a.flac",
                "b/01.flac"
            ]
        );
    }
}
