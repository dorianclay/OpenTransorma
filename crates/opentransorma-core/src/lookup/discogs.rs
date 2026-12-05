//! Discogs (API v2, with the user's personal access token): Genre, Style, and covers
//! MusicBrainz lacks. Only an Album title, an Artist and a Title ever go into a request.

use serde_json::Value;

use super::matching::{Release, Track};
use super::query;

/// How many search answers are looked at closely.
pub const CANDIDATES: usize = 3;

/// Releases called `album` by `artist`.
pub fn album_search(album: &str, artist: &str) -> String {
    format!(
        "/database/search?type=release&artist={}&release_title={}&per_page=5",
        query(artist),
        query(album)
    )
}

/// Releases with a track called `title` by `artist`, for a loose track.
pub fn track_search(title: &str, artist: &str) -> String {
    format!(
        "/database/search?type=release&artist={}&track={}&per_page=5",
        query(artist),
        query(title)
    )
}

pub fn parse_search(body: &[u8]) -> Vec<String> {
    let Ok(v) = serde_json::from_slice::<Value>(body) else {
        return Vec::new();
    };
    v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["id"].as_u64())
        .map(|id| id.to_string())
        .take(CANDIDATES)
        .collect()
}

pub fn release(id: &str) -> String {
    format!("/releases/{}", query(id))
}

/// A Discogs Artist name without its disambiguation number ("Nirvana (2)") or the
/// asterisk marking a name variation.
fn artist_name(a: &Value) -> String {
    let name = a["anv"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| a["name"].as_str())
        .unwrap_or_default()
        .trim()
        .trim_end_matches('*');
    let name = match name.rsplit_once(" (") {
        Some((base, n))
            if n.ends_with(')') && n[..n.len() - 1].bytes().all(|b| b.is_ascii_digit()) =>
        {
            base
        }
        _ => name,
    };
    name.trim().to_owned()
}

fn credit(v: &Value) -> Option<String> {
    let artists = v.as_array()?;
    let mut out = String::new();
    for (i, a) in artists.iter().enumerate() {
        out.push_str(&artist_name(a));
        let join = a["join"].as_str().unwrap_or_default().trim();
        if i + 1 < artists.len() {
            match join {
                "" => out.push_str(", "),
                "," => out.push_str(", "),
                j => {
                    out.push(' ');
                    out.push_str(j);
                    out.push(' ');
                }
            }
        }
    }
    let out = out.trim().to_owned();
    (!out.is_empty()).then_some(out)
}

/// "4:44" or "1:02:03" in milliseconds.
fn duration_ms(text: &str) -> Option<u64> {
    let mut total = 0u64;
    let mut parts = 0;
    for part in text.trim().split(':') {
        total = total * 60 + part.trim().parse::<u64>().ok()?;
        parts += 1;
    }
    (parts >= 2 && total > 0).then_some(total * 1000)
}

/// A track position ("3", "A1", "2-5", "CD2-5"): its disc, when written, and number.
fn position(text: &str) -> (Option<u32>, Option<u32>) {
    let trailing = |s: &str| -> Option<u32> {
        let digits: String = s
            .chars()
            .rev()
            .take_while(char::is_ascii_digit)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        digits.parse().ok()
    };
    match text.split_once(['-', '.']) {
        Some((disc, number)) => (trailing(disc), trailing(number)),
        None => (None, trailing(text)),
    }
}

pub fn parse_release(body: &[u8]) -> Option<Release> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let id = v["id"].as_u64()?.to_string();
    let mut tracks = Vec::new();
    for t in v["tracklist"].as_array().into_iter().flatten() {
        if t["type_"].as_str().is_some_and(|k| k != "track") {
            continue;
        }
        let Some(title) = t["title"].as_str() else {
            continue;
        };
        let (disc, number) = position(t["position"].as_str().unwrap_or_default());
        tracks.push(Track {
            title: title.to_owned(),
            artist: credit(&t["artists"]),
            length_ms: t["duration"].as_str().and_then(duration_ms),
            number,
            disc: disc.unwrap_or(1),
        });
    }
    let strings = |key: &str| -> Vec<String> {
        v[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|g| g.as_str())
            .map(str::to_owned)
            .collect()
    };
    let images = v["images"].as_array().cloned().unwrap_or_default();
    let cover_url = images
        .iter()
        .find(|i| i["type"].as_str() == Some("primary"))
        .or_else(|| images.first())
        .and_then(|i| i["uri"].as_str())
        .filter(|u| !u.is_empty())
        .map(str::to_owned);
    Some(Release {
        title: v["title"].as_str()?.to_owned(),
        artist: credit(&v["artists"])?,
        year: v["year"].as_i64().filter(|y| *y > 0).map(|y| y as i32),
        discs: tracks.iter().map(|t| t.disc).max().unwrap_or(1),
        tracks,
        genres: strings("genres"),
        styles: strings("styles"),
        cover_url,
        id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_positions_and_durations() {
        assert_eq!(position("3"), (None, Some(3)));
        assert_eq!(position("A1"), (None, Some(1)));
        assert_eq!(position("2-5"), (Some(2), Some(5)));
        assert_eq!(position("CD2-5"), (Some(2), Some(5)));
        assert_eq!(duration_ms("4:44"), Some(284_000));
        assert_eq!(duration_ms("1:02:03"), Some(3_723_000));
        assert_eq!(duration_ms(""), None);
    }

    #[test]
    fn drops_disambiguation_from_artist_names() {
        let v: Value = serde_json::json!([
            {"name": "Nirvana (2)", "anv": "", "join": "&"},
            {"name": "Someone", "anv": "Some One*", "join": ""}
        ]);
        assert_eq!(credit(&v).as_deref(), Some("Nirvana & Some One"));
    }
}
