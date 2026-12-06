//! How sure a release is the Album the Songs come from: titles and Artists compared
//! after folding, each Song matched to one track by its Title (or, with no Title, by its
//! track number), and every match checked against the Song's length.

use serde::{Deserialize, Serialize};

use crate::fold::fold;

/// Below this nothing is offered.
pub const THRESHOLD: f64 = 0.85;

/// How similar a Song's Title must be to a track's for them to match at all.
pub const TITLE_MATCH: f64 = 0.8;

/// How far a track's length may be from the Song's: 3 seconds, or 2% of a long Song.
pub fn tolerance_ms(length_ms: u64) -> u64 {
    (length_ms / 50).max(3_000)
}

/// A release as the services describe it, kept in the cache.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub id: String,
    pub title: String,
    /// The release's Artist credit as written ("A & B").
    pub artist: String,
    /// The year it first came out.
    pub year: Option<i32>,
    pub tracks: Vec<Track>,
    /// How many discs (media) it has.
    pub discs: u32,
    pub genres: Vec<String>,
    pub styles: Vec<String>,
    /// Where its front cover is, if it has one.
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub title: String,
    /// The track's own Artist credit, when it has one.
    pub artist: Option<String>,
    pub length_ms: Option<u64>,
    pub number: Option<u32>,
    pub disc: u32,
}

/// A Song as matching sees it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LocalTrack {
    /// `None` when the Song has no real Title (empty, or only the file name).
    pub title: Option<String>,
    pub length_ms: Option<u64>,
    pub number: Option<u32>,
    pub disc: Option<u32>,
}

/// How well a release fits.
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumMatch {
    /// 0 to 1.
    pub confidence: f64,
    /// For each Song, the track it matched and how well (0 to 1).
    pub songs: Vec<Option<(usize, f64)>>,
}

/// Folded, with `&` read as "and" and punctuation ignored.
pub fn norm(text: &str) -> String {
    let folded = fold(text).replace('&', " and ");
    let mapped: String = folded
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 1 for the same text (after [`norm`]), falling with the edit distance; 0 if either
/// is empty.
pub fn similarity(a: &str, b: &str) -> f64 {
    let (a, b) = (norm(a), norm(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let longest = a.len().max(b.len());
    1.0 - levenshtein(&a, &b) as f64 / longest as f64
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        current[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let substitute = previous[j] + usize::from(ca != cb);
            current[j + 1] = substitute.min(previous[j + 1] + 1).min(current[j] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

/// Whether two lengths agree: `None` when either is unknown.
fn lengths_agree(song: Option<u64>, track: Option<u64>) -> Option<bool> {
    let (song, track) = (song?, track?);
    Some(song.abs_diff(track) <= tolerance_ms(song))
}

/// How well one Song fits one track, if it can be that track at all.
fn track_score(song: &LocalTrack, track: &Track) -> Option<f64> {
    let lengths = lengths_agree(song.length_ms, track.length_ms);
    if lengths == Some(false) {
        return None;
    }
    let checked = if lengths == Some(true) { 1.0 } else { 0.95 };
    match &song.title {
        Some(title) => {
            let s = similarity(title, &track.title);
            (s >= TITLE_MATCH).then_some(s * checked)
        }
        // No Title: the track number (and disc, if known) must agree, and so must the
        // length.
        None => {
            let same_number = song.number.is_some() && song.number == track.number;
            let same_disc = song.disc.is_none_or(|d| d == track.disc);
            (same_number && same_disc && lengths == Some(true)).then_some(0.9)
        }
    }
}

/// Matches `songs` to `release`'s tracks, each track at most once, best fits first, and
/// scores the release: Album title 20%, Artist 20%, the Songs' matches 60% (a Song that
/// matched no track counts 0). With no `album` (a loose track), the title counts as a
/// match.
pub fn match_release(
    album: Option<&str>,
    artist: &str,
    songs: &[LocalTrack],
    release: &Release,
) -> AlbumMatch {
    let mut pairs = Vec::new();
    for (i, song) in songs.iter().enumerate() {
        for (j, track) in release.tracks.iter().enumerate() {
            if let Some(score) = track_score(song, track) {
                pairs.push((score, i, j));
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut matched: Vec<Option<(usize, f64)>> = vec![None; songs.len()];
    let mut used = vec![false; release.tracks.len()];
    for (score, i, j) in pairs {
        if matched[i].is_none() && !used[j] {
            matched[i] = Some((j, score));
            used[j] = true;
        }
    }
    let album_score = album.map_or(1.0, |a| similarity(a, &release.title));
    let artist_score = similarity(artist, &release.artist);
    let songs_score = if songs.is_empty() {
        0.0
    } else {
        matched.iter().flatten().map(|(_, s)| s).sum::<f64>() / songs.len() as f64
    };
    AlbumMatch {
        confidence: 0.2 * album_score + 0.2 * artist_score + 0.6 * songs_score,
        songs: matched,
    }
}

/// A recording found for a loose track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordingHit {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub length_ms: Option<u64>,
    /// The year it first came out.
    pub year: Option<i32>,
    /// The titles of the official studio Albums it is on (no compilations, live
    /// albums…), each once.
    pub albums: Vec<String>,
}

/// How sure a recording is the loose track: Title 45%, Artist 35%, length 20% (half
/// when either length is unknown). `None` when the lengths disagree or the Title is too
/// far off.
pub fn match_recording(
    title: &str,
    artist: &str,
    length_ms: Option<u64>,
    hit: &RecordingHit,
) -> Option<f64> {
    let title_score = similarity(title, &hit.title);
    if title_score < TITLE_MATCH {
        return None;
    }
    let length_score = match lengths_agree(length_ms, hit.length_ms) {
        Some(false) => return None,
        Some(true) => 1.0,
        None => 0.5,
    };
    Some(0.45 * title_score + 0.35 * similarity(artist, &hit.artist) + 0.2 * length_score)
}
