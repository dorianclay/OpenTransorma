//! MusicBrainz (web service v2, JSON) and the Cover Art Archive: the requests lookup
//! makes and how their answers are read. Only an Album title, an Artist and a Title
//! ever go into a request.

use serde_json::Value;

use super::matching::{RecordingHit, Release, Track};
use super::query;

/// Search answers below this MusicBrainz score aren't considered.
const MIN_SCORE: u64 = 50;

/// How many releases of a search are looked at closely.
pub const CANDIDATES: usize = 3;

/// A Lucene phrase, quoted, for MusicBrainz' search.
fn phrase(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// Releases called `album` by `artist`: the path and query (after the base URL).
pub fn release_search(album: &str, artist: &str) -> String {
    let lucene = format!("release:{} AND artist:{}", phrase(album), phrase(artist));
    format!("/ws/2/release?query={}&fmt=json&limit=5", query(&lucene))
}

/// The ids of a release search's best answers.
pub fn parse_release_search(body: &[u8]) -> Vec<String> {
    let Ok(v) = serde_json::from_slice::<Value>(body) else {
        return Vec::new();
    };
    v["releases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["score"].as_u64().unwrap_or(0) >= MIN_SCORE)
        .filter_map(|r| r["id"].as_str().map(str::to_owned))
        .take(CANDIDATES)
        .collect()
}

/// One release with its tracks.
pub fn release(id: &str) -> String {
    format!(
        "/ws/2/release/{}?inc=recordings+artist-credits+release-groups&fmt=json",
        query(id)
    )
}

/// An Artist credit as written: each name followed by its join phrase.
fn credit(v: &Value) -> Option<String> {
    let parts = v.as_array()?;
    let text: String = parts
        .iter()
        .map(|p| {
            format!(
                "{}{}",
                p["name"].as_str().unwrap_or_default(),
                p["joinphrase"].as_str().unwrap_or_default()
            )
        })
        .collect();
    let text = text.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// The year of a MusicBrainz date (`YYYY`, `YYYY-MM` or `YYYY-MM-DD`).
fn year_of(v: &Value) -> Option<i32> {
    let date = v.as_str()?;
    date.get(..4)?.parse().ok().filter(|y| *y > 0)
}

/// A release lookup's answer. Its cover is at the Cover Art Archive (`caa`, its base
/// URL) when the release says it has a front image there.
pub fn parse_release(body: &[u8], caa: &str) -> Option<Release> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let id = v["id"].as_str()?.to_owned();
    let mut tracks = Vec::new();
    let media = v["media"].as_array().cloned().unwrap_or_default();
    for (i, medium) in media.iter().enumerate() {
        let disc = medium["position"]
            .as_u64()
            .map_or(i as u32 + 1, |p| p as u32);
        for t in medium["tracks"].as_array().into_iter().flatten() {
            let Some(title) = t["title"]
                .as_str()
                .or_else(|| t["recording"]["title"].as_str())
            else {
                continue;
            };
            tracks.push(Track {
                title: title.to_owned(),
                artist: credit(&t["artist-credit"]),
                length_ms: t["length"]
                    .as_u64()
                    .or_else(|| t["recording"]["length"].as_u64()),
                number: t["position"].as_u64().map(|n| n as u32),
                disc,
            });
        }
    }
    let cover_url = (v["cover-art-archive"]["front"].as_bool() == Some(true))
        .then(|| format!("{caa}/release/{}/front-1200", query(&id)));
    Some(Release {
        title: v["title"].as_str()?.to_owned(),
        artist: credit(&v["artist-credit"])?,
        year: year_of(&v["release-group"]["first-release-date"]).or_else(|| year_of(&v["date"])),
        tracks,
        discs: media.len().max(1) as u32,
        genres: Vec::new(),
        styles: Vec::new(),
        cover_url,
        id,
    })
}

/// Recordings called `title` by `artist`, for a loose track.
pub fn recording_search(title: &str, artist: &str) -> String {
    let lucene = format!("recording:{} AND artist:{}", phrase(title), phrase(artist));
    format!("/ws/2/recording?query={}&fmt=json&limit=5", query(&lucene))
}

pub fn parse_recording_search(body: &[u8]) -> Vec<RecordingHit> {
    let Ok(v) = serde_json::from_slice::<Value>(body) else {
        return Vec::new();
    };
    let mut hits = Vec::new();
    for r in v["recordings"].as_array().into_iter().flatten() {
        if r["score"].as_u64().unwrap_or(0) < MIN_SCORE {
            continue;
        }
        let (Some(id), Some(title), Some(artist)) = (
            r["id"].as_str(),
            r["title"].as_str(),
            credit(&r["artist-credit"]),
        ) else {
            continue;
        };
        let mut albums: Vec<String> = Vec::new();
        for release in r["releases"].as_array().into_iter().flatten() {
            let group = &release["release-group"];
            let studio_album = release["status"].as_str() == Some("Official")
                && group["primary-type"].as_str() == Some("Album")
                && group["secondary-types"]
                    .as_array()
                    .is_none_or(|t| t.is_empty());
            if let (true, Some(name)) = (studio_album, release["title"].as_str())
                && !albums
                    .iter()
                    .any(|a| super::matching::norm(a) == super::matching::norm(name))
            {
                albums.push(name.to_owned());
            }
        }
        hits.push(RecordingHit {
            id: id.to_owned(),
            title: title.to_owned(),
            artist,
            length_ms: r["length"].as_u64(),
            year: year_of(&r["first-release-date"]),
            albums,
        });
    }
    hits
}
