//! Looking up missing Tags and front covers online (docs/spec/metadata-lookup.md):
//! MusicBrainz first (identity, titles, track and disc numbers, year, Album Artist), its
//! covers from the Cover Art Archive, and Discogs (only with the user's token) for Genre,
//! Style and covers MusicBrainz lacks. Results are **suggestions** stored per Song and
//! field; nothing here writes a file.
//!
//! - **What is sent:** only an Album title, an Artist and a Title, as a search
//!   ([`musicbrainz`], [`discogs`]). Lengths are compared here, never sent. Nothing about
//!   files, paths, audio or the user goes out; the User-Agent names the app and its
//!   repository ([`http::user_agent`]).
//! - **One Album at a time** ([`Group`]): the Songs of one Album are looked up together
//!   and matched to a release's tracks ([`matching`]); a Song on no Album alone, by its
//!   Artist and Title.
//! - **Confidence:** below [`matching::THRESHOLD`] nothing is offered.
//! - **Rate limits:** one request a second to each service ([`limit`]), and the services'
//!   "slow down" answers are obeyed.
//! - **Cache** ([`cache`]): every answer, "not found" included, is kept on this device, so
//!   nothing is asked twice.
//! - **Offline or failing services** end a [`Lookup::look_up`] with an error and record
//!   nothing, so the caller tries the same Album again later; never an error per Song.
//!
//! The Library side (which Songs, storing suggestions, accepting and dismissing them) is
//! in `store.rs`; the app's background worker drives both.

pub mod cache;
pub mod discogs;
pub mod http;
pub mod limit;
pub mod matching;
pub mod musicbrainz;
pub(crate) mod store;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::app_data::{AppData, AppDataError};
use crate::queue::SongId;
use cache::{CacheError, LookupCache};
use http::{Http, NetError};
use limit::RateLimiter;
use matching::{LocalTrack, Release, THRESHOLD};

pub use store::{
    Accepted, Progress, Suggestion, SuggestionPage, accept, dismiss,
    forget_checked_without_discogs, group_for, next_group, progress, record, suggestion_cover,
    suggestions,
};

/// A field lookup can suggest, by the tag editor's name for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Field {
    #[serde(rename = "TITLE")]
    Title,
    #[serde(rename = "ARTIST")]
    Artist,
    #[serde(rename = "ALBUM")]
    Album,
    #[serde(rename = "ALBUMARTIST")]
    AlbumArtist,
    #[serde(rename = "DATE")]
    Date,
    #[serde(rename = "TRACKNUMBER")]
    TrackNumber,
    #[serde(rename = "DISCNUMBER")]
    DiscNumber,
    #[serde(rename = "GENRE")]
    Genre,
    #[serde(rename = "STYLE")]
    Style,
    /// The embedded front cover.
    #[serde(rename = "COVER")]
    Cover,
}

impl Field {
    pub const ALL: [Field; 10] = [
        Field::Title,
        Field::Artist,
        Field::Album,
        Field::AlbumArtist,
        Field::Date,
        Field::TrackNumber,
        Field::DiscNumber,
        Field::Genre,
        Field::Style,
        Field::Cover,
    ];

    /// The fields whose gap gets a Song looked up (the issue's list: Title, Artist,
    /// Album, Album Artist, Year, Genre, cover). The others are only filled alongside.
    pub const TRIGGERS: [Field; 7] = [
        Field::Title,
        Field::Artist,
        Field::Album,
        Field::AlbumArtist,
        Field::Date,
        Field::Genre,
        Field::Cover,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Field::Title => "TITLE",
            Field::Artist => "ARTIST",
            Field::Album => "ALBUM",
            Field::AlbumArtist => "ALBUMARTIST",
            Field::Date => "DATE",
            Field::TrackNumber => "TRACKNUMBER",
            Field::DiscNumber => "DISCNUMBER",
            Field::Genre => "GENRE",
            Field::Style => "STYLE",
            Field::Cover => "COVER",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.as_str() == s)
    }
}

/// Where a suggestion came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    MusicBrainz,
    CoverArtArchive,
    Discogs,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::MusicBrainz => "musicbrainz",
            Source::CoverArtArchive => "coverartarchive",
            Source::Discogs => "discogs",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [
            Source::MusicBrainz,
            Source::CoverArtArchive,
            Source::Discogs,
        ]
        .into_iter()
        .find(|f| f.as_str() == s)
    }
}

/// How a Song's lookup ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// None of the fields that trigger a lookup is missing.
    NothingMissing,
    /// Too little to ask with (no Artist, or no Album and no Title).
    TooLittle,
    NotFound,
    /// Something was found, but not surely enough to offer.
    LowConfidence,
    Matched,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::NothingMissing => "nothing_missing",
            Outcome::TooLittle => "too_little",
            Outcome::NotFound => "not_found",
            Outcome::LowConfidence => "low_confidence",
            Outcome::Matched => "matched",
        }
    }
}

/// The Songs looked up together: one Album's, or one loose track.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    /// The Album title; `None` for a loose track.
    pub album: Option<String>,
    /// Who to ask for: the Album Artist, else the first Song's Artist.
    pub artist: Option<String>,
    pub songs: Vec<GroupSong>,
}

/// One Song as lookup sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupSong {
    pub id: SongId,
    /// Its file, to see whether it has a front cover ([`Group::check_covers`]).
    pub path: PathBuf,
    pub cloud_only: bool,
    /// The file's size and modified time when the group was made: if they change before
    /// the result is recorded, the Song is looked up again.
    pub size: Option<i64>,
    pub mtime: Option<i64>,
    /// Its Title, unless it has none or only the file name.
    pub title: Option<String>,
    pub length_ms: Option<u64>,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    /// The fields it leaves empty. `COVER` is added by [`Group::check_covers`].
    pub missing: BTreeSet<Field>,
    /// Each field's values as the file holds them now (what a suggestion would replace).
    pub current: BTreeMap<Field, Vec<String>>,
}

impl GroupSong {
    fn local(&self) -> LocalTrack {
        LocalTrack {
            title: self.title.clone(),
            length_ms: self.length_ms,
            number: self.track_no,
            disc: self.disc_no,
        }
    }

    fn triggers(&self) -> bool {
        Field::TRIGGERS.iter().any(|f| self.missing.contains(f))
    }
}

impl Group {
    /// Reads whether each Song's file has a front cover, adding `COVER` to what it
    /// misses if not. Never on the Library thread: it reads the files. A cloud-only file
    /// isn't read (that would download it), so it is taken to have one.
    pub fn check_covers(&mut self) {
        for song in &mut self.songs {
            if song.cloud_only {
                continue;
            }
            if crate::now_playing::embedded_artwork(&song.path).is_none() {
                song.missing.insert(Field::Cover);
            }
        }
    }
}

/// What lookup found for one Song.
#[derive(Debug, Clone, PartialEq)]
pub struct SongOutcome {
    pub song: SongId,
    pub outcome: Outcome,
    /// Genre, Style or a cover are still missing, and Discogs wasn't asked (no token).
    pub needs_discogs: bool,
    pub suggestions: Vec<Suggested>,
}

/// A value found for one field of one Song.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggested {
    pub field: Field,
    /// The values (for `COVER`, the image's SHA-256 in this device's cache).
    pub values: Vec<String>,
    pub source: Source,
    pub release_id: String,
    pub release_title: String,
    pub confidence: f64,
    /// For `COVER`, the image's type (`image/jpeg`…).
    pub media_type: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum LookupError {
    /// No network, or a service didn't answer. Try again later.
    #[error("offline or unreachable: {0}")]
    Offline(String),
    /// A service asked us to slow down for this long.
    #[error("asked to wait {0:?}")]
    Busy(Duration),
    /// A service answered with a server error.
    #[error("the service answered {0}")]
    Unavailable(u16),
    /// Discogs refused the token.
    #[error("Discogs refused the token")]
    DiscogsRefused,
    #[error(transparent)]
    Cache(#[from] CacheError),
}

/// Where each service is. Tests point these at a local mock server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub musicbrainz: String,
    pub coverartarchive: String,
    pub discogs: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            musicbrainz: "https://musicbrainz.org".into(),
            coverartarchive: "https://coverartarchive.org".into(),
            discogs: "https://api.discogs.com".into(),
        }
    }
}

/// The services, each behind its rate limit and the cache.
pub struct Lookup {
    http: Arc<dyn Http>,
    endpoints: Endpoints,
    cache: LookupCache,
    musicbrainz: RateLimiter,
    coverartarchive: RateLimiter,
    discogs: RateLimiter,
}

/// MusicBrainz allows one request a second.
pub const MUSICBRAINZ_INTERVAL: Duration = Duration::from_secs(1);
/// The Cover Art Archive has no published limit; it gets MusicBrainz' (polite) one.
pub const COVERARTARCHIVE_INTERVAL: Duration = Duration::from_secs(1);
/// Discogs allows 60 authenticated requests a minute.
pub const DISCOGS_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Service {
    MusicBrainz,
    CoverArtArchive,
    Discogs,
}

impl Lookup {
    pub fn new(http: Arc<dyn Http>, endpoints: Endpoints, cache: LookupCache) -> Self {
        Self::with_intervals(
            http,
            endpoints,
            cache,
            [
                MUSICBRAINZ_INTERVAL,
                COVERARTARCHIVE_INTERVAL,
                DISCOGS_INTERVAL,
            ],
        )
    }

    /// [`Lookup::new`] with other rate limits (MusicBrainz, Cover Art Archive, Discogs),
    /// for tests.
    pub fn with_intervals(
        http: Arc<dyn Http>,
        endpoints: Endpoints,
        cache: LookupCache,
        intervals: [Duration; 3],
    ) -> Self {
        Self {
            http,
            endpoints,
            cache,
            musicbrainz: RateLimiter::new(intervals[0]),
            coverartarchive: RateLimiter::new(intervals[1]),
            discogs: RateLimiter::new(intervals[2]),
        }
    }

    pub fn cache(&self) -> &LookupCache {
        &self.cache
    }

    fn limiter(&self, service: Service) -> &RateLimiter {
        match service {
            Service::MusicBrainz => &self.musicbrainz,
            Service::CoverArtArchive => &self.coverartarchive,
            Service::Discogs => &self.discogs,
        }
    }

    /// One `GET`, within the service's rate limit. `Ok(None)` for "nothing there" (404,
    /// a refused query, a too-large answer).
    fn fetch(
        &self,
        service: Service,
        url: &str,
        token: Option<&str>,
    ) -> Result<Option<Vec<u8>>, LookupError> {
        let limiter = self.limiter(service);
        limiter.wait();
        let auth = token.map(|t| format!("Discogs token={t}"));
        let headers: Vec<(&str, &str)> = auth
            .as_deref()
            .map(|a| ("Authorization", a))
            .into_iter()
            .collect();
        let response = match self.http.get(url, &headers) {
            Ok(r) => r,
            Err(NetError::TooLarge) => return Ok(None),
            Err(NetError::Unreachable(why)) => return Err(LookupError::Offline(why)),
        };
        match response.status {
            200..=299 => Ok(Some(response.body)),
            401 | 403 if service == Service::Discogs => Err(LookupError::DiscogsRefused),
            429 | 503 => {
                let pause = Duration::from_secs(response.retry_after.unwrap_or(30).clamp(1, 3600));
                limiter.hold(pause);
                Err(LookupError::Busy(pause))
            }
            500..=599 => Err(LookupError::Unavailable(response.status)),
            _ => Ok(None),
        }
    }

    /// `path` (with its query) from `service`, through the cache: read back if it was
    /// asked before, else fetched, read with `parse` and kept, "not found" included.
    fn cached<T: Serialize + DeserializeOwned>(
        &self,
        service: Service,
        path: &str,
        token: Option<&str>,
        parse: impl FnOnce(&[u8]) -> Option<T>,
    ) -> Result<Option<T>, LookupError> {
        let key = format!("{service:?}:{path}");
        if let Some(hit) = self.cache.get(&key)? {
            return Ok(hit.and_then(|json| serde_json::from_str(&json).ok()));
        }
        let base = match service {
            Service::MusicBrainz => &self.endpoints.musicbrainz,
            Service::CoverArtArchive => &self.endpoints.coverartarchive,
            Service::Discogs => &self.endpoints.discogs,
        };
        let value = self
            .fetch(service, &format!("{base}{path}"), token)?
            .and_then(|body| parse(&body));
        let json = value.as_ref().and_then(|v| serde_json::to_string(v).ok());
        self.cache.put(&key, json.as_deref())?;
        Ok(value)
    }

    /// A front cover image, checked as the tag editor would ([`crate::tags::write::check_cover`])
    /// and kept in the cache: its SHA-256 and type. Images are fetched without the
    /// Discogs token.
    fn cover(&self, service: Service, url: &str) -> Result<Option<(String, String)>, LookupError> {
        let key = format!("cover:{url}");
        if let Some(hit) = self.cache.get(&key)? {
            match hit {
                None => return Ok(None),
                Some(sha) => {
                    if let Some(bytes) = self.cache.cover(&sha) {
                        return Ok(media_type(&bytes).map(|t| (sha, t.to_owned())));
                    }
                }
            }
        }
        let found = self.fetch(service, url, None)?.and_then(|bytes| {
            crate::tags::write::check_cover(&bytes).ok()?;
            let kind = media_type(&bytes)?;
            Some((bytes, kind))
        });
        let stored = match found {
            Some((bytes, kind)) => Some((self.cache.store_cover(&bytes)?, kind.to_owned())),
            None => None,
        };
        self.cache
            .put(&key, stored.as_ref().map(|(sha, _)| sha.as_str()))?;
        Ok(stored)
    }

    /// Looks up one group. Asks only when a Song misses a field that triggers a lookup;
    /// Discogs only with `discogs_token`. Fails, recording nothing, when a service can't
    /// be reached or asks us to wait: try the group again later (answers already
    /// received are in the cache).
    pub fn look_up(
        &self,
        group: &Group,
        discogs_token: Option<&str>,
    ) -> Result<Vec<SongOutcome>, LookupError> {
        let mut out: Vec<SongOutcome> = group
            .songs
            .iter()
            .map(|s| SongOutcome {
                song: s.id,
                outcome: Outcome::NothingMissing,
                needs_discogs: false,
                suggestions: Vec::new(),
            })
            .collect();
        if !group.songs.iter().any(GroupSong::triggers) {
            return Ok(out);
        }
        let Some(artist) = group.artist.as_deref().filter(|a| !a.trim().is_empty()) else {
            out.iter_mut().for_each(|o| o.outcome = Outcome::TooLittle);
            return Ok(out);
        };
        let best = match group.album.as_deref() {
            Some(album) => self.look_up_album(group, album, artist, discogs_token, &mut out)?,
            None => self.look_up_loose(group, artist, discogs_token, &mut out)?,
        };
        for (o, song) in out.iter_mut().zip(&group.songs) {
            o.outcome = match best {
                _ if !song.triggers() && o.suggestions.is_empty() => Outcome::NothingMissing,
                Best::TooLittle => Outcome::TooLittle,
                Best::None => Outcome::NotFound,
                Best::Low => Outcome::LowConfidence,
                Best::Matched => Outcome::Matched,
            };
            let still =
                |f: Field| song.missing.contains(&f) && !o.suggestions.iter().any(|s| s.field == f);
            o.needs_discogs = discogs_token.is_none()
                && best != Best::TooLittle
                && (still(Field::Genre) || still(Field::Cover));
        }
        Ok(out)
    }

    /// Every candidate release `ids` names, through `fetch_release`, with how well it
    /// fits; the best.
    fn best_release(
        &self,
        ids: Vec<String>,
        album: Option<&str>,
        artist: &str,
        locals: &[LocalTrack],
        fetch_release: impl Fn(&str) -> Result<Option<Release>, LookupError>,
    ) -> Result<Option<(Release, matching::AlbumMatch)>, LookupError> {
        let mut best: Option<(Release, matching::AlbumMatch)> = None;
        for id in ids {
            let Some(release) = fetch_release(&id)? else {
                continue;
            };
            let m = matching::match_release(album, artist, locals, &release);
            if best
                .as_ref()
                .is_none_or(|(_, b)| m.confidence > b.confidence)
            {
                best = Some((release, m));
            }
        }
        Ok(best)
    }

    fn look_up_album(
        &self,
        group: &Group,
        album: &str,
        artist: &str,
        token: Option<&str>,
        out: &mut [SongOutcome],
    ) -> Result<Best, LookupError> {
        let locals: Vec<LocalTrack> = group.songs.iter().map(GroupSong::local).collect();
        let mut best = Best::None;

        // MusicBrainz.
        let ids = self
            .cached(
                Service::MusicBrainz,
                &musicbrainz::release_search(album, artist),
                None,
                |b| found(musicbrainz::parse_release_search(b)),
            )?
            .unwrap_or_default();
        let caa = self.endpoints.coverartarchive.clone();
        let mb = self.best_release(ids, Some(album), artist, &locals, |id| {
            self.cached(Service::MusicBrainz, &musicbrainz::release(id), None, |b| {
                musicbrainz::parse_release(b, &caa)
            })
        })?;
        if let Some((release, m)) = &mb {
            best = best.max(Best::of(m.confidence));
            if m.confidence >= THRESHOLD {
                let at = Found::new(Source::MusicBrainz, release, m.confidence);
                let cover = if group
                    .songs
                    .iter()
                    .any(|s| s.missing.contains(&Field::Cover))
                {
                    match &release.cover_url {
                        Some(url) => self.cover(Service::CoverArtArchive, url)?,
                        None => None,
                    }
                } else {
                    None
                };
                for (i, (song, o)) in group.songs.iter().zip(out.iter_mut()).enumerate() {
                    let s = &mut o.suggestions;
                    at.offer(s, song, Field::AlbumArtist, &release.artist);
                    if let Some(year) = release.year {
                        at.offer(s, song, Field::Date, &year.to_string());
                    }
                    if let Some((sha, kind)) = &cover {
                        at.offer_cover(s, song, Source::CoverArtArchive, sha, kind);
                    }
                    let Some((t, score)) = m.songs[i] else {
                        continue;
                    };
                    let track = &release.tracks[t];
                    let at = Found::new(Source::MusicBrainz, release, m.confidence.min(score));
                    if at.confidence < THRESHOLD {
                        continue;
                    }
                    at.offer(s, song, Field::Title, &track.title);
                    at.offer(
                        s,
                        song,
                        Field::Artist,
                        track.artist.as_deref().unwrap_or(&release.artist),
                    );
                    if let Some(n) = track.number {
                        at.offer(s, song, Field::TrackNumber, &n.to_string());
                    }
                    if release.discs > 1 {
                        at.offer(s, song, Field::DiscNumber, &track.disc.to_string());
                    }
                }
            }
        }

        // Discogs: Genre (Style comes along), and the year or cover MusicBrainz didn't
        // give.
        let wanted = |out: &[SongOutcome]| {
            group.songs.iter().zip(out).any(|(song, o)| {
                [Field::Genre, Field::Cover, Field::Date]
                    .into_iter()
                    .any(|f| {
                        song.missing.contains(&f) && !o.suggestions.iter().any(|s| s.field == f)
                    })
            })
        };
        if let Some(token) = token
            && wanted(out)
        {
            let ids = self
                .cached(
                    Service::Discogs,
                    &discogs::album_search(album, artist),
                    Some(token),
                    |b| found(discogs::parse_search(b)),
                )?
                .unwrap_or_default();
            let found = self.best_release(ids, Some(album), artist, &locals, |id| {
                self.cached(
                    Service::Discogs,
                    &discogs::release(id),
                    Some(token),
                    discogs::parse_release,
                )
            })?;
            if let Some((release, m)) = &found {
                best = best.max(Best::of(m.confidence));
                if m.confidence >= THRESHOLD {
                    self.offer_discogs(group, release, m.confidence, out)?;
                }
            }
        }
        Ok(best)
    }

    /// Genre, Style, and the year and cover if MusicBrainz didn't give them, from a
    /// Discogs release.
    fn offer_discogs(
        &self,
        group: &Group,
        release: &Release,
        confidence: f64,
        out: &mut [SongOutcome],
    ) -> Result<(), LookupError> {
        let at = Found::new(Source::Discogs, release, confidence);
        let needs_cover = group.songs.iter().zip(out.iter()).any(|(song, o)| {
            song.missing.contains(&Field::Cover)
                && !o.suggestions.iter().any(|s| s.field == Field::Cover)
        });
        let cover = match (&release.cover_url, needs_cover && group.album.is_some()) {
            (Some(url), true) => self.cover(Service::Discogs, url)?,
            _ => None,
        };
        for (song, o) in group.songs.iter().zip(out.iter_mut()) {
            let s = &mut o.suggestions;
            at.offer_values(s, song, Field::Genre, &release.genres);
            at.offer_values(s, song, Field::Style, &release.styles);
            if let Some(year) = release.year {
                at.offer(s, song, Field::Date, &year.to_string());
            }
            if let Some((sha, kind)) = &cover {
                at.offer_cover(s, song, Source::Discogs, sha, kind);
            }
        }
        Ok(())
    }

    fn look_up_loose(
        &self,
        group: &Group,
        artist: &str,
        token: Option<&str>,
        out: &mut [SongOutcome],
    ) -> Result<Best, LookupError> {
        let [song] = group.songs.as_slice() else {
            return Ok(Best::TooLittle);
        };
        let Some(title) = song.title.as_deref() else {
            return Ok(Best::TooLittle);
        };
        let o = &mut out[0];
        let mut best = Best::None;

        let hits = self
            .cached(
                Service::MusicBrainz,
                &musicbrainz::recording_search(title, artist),
                None,
                |b| found(musicbrainz::parse_recording_search(b)),
            )?
            .unwrap_or_default();
        let top = hits
            .iter()
            .filter_map(|h| {
                matching::match_recording(title, artist, song.length_ms, h).map(|c| (h, c))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((hit, confidence)) = top {
            best = best.max(Best::of(confidence));
            if confidence >= THRESHOLD {
                let at = Found {
                    source: Source::MusicBrainz,
                    release_id: hit.id.clone(),
                    release_title: hit.title.clone(),
                    confidence,
                };
                if let Some(year) = hit.year {
                    at.offer(&mut o.suggestions, song, Field::Date, &year.to_string());
                }
                // An Album only when the recording is on exactly one studio Album.
                if let [album] = hit.albums.as_slice() {
                    at.offer(&mut o.suggestions, song, Field::Album, album);
                }
            }
        }

        let wants_genre = [Field::Genre, Field::Date]
            .into_iter()
            .any(|f| song.missing.contains(&f) && !o.suggestions.iter().any(|s| s.field == f));
        if let Some(token) = token
            && wants_genre
        {
            let ids = self
                .cached(
                    Service::Discogs,
                    &discogs::track_search(title, artist),
                    Some(token),
                    |b| found(discogs::parse_search(b)),
                )?
                .unwrap_or_default();
            let locals = [song.local()];
            let found = self.best_release(ids, None, artist, &locals, |id| {
                self.cached(
                    Service::Discogs,
                    &discogs::release(id),
                    Some(token),
                    discogs::parse_release,
                )
            })?;
            if let Some((release, m)) = &found {
                best = best.max(Best::of(m.confidence));
                if m.confidence >= THRESHOLD {
                    self.offer_discogs(group, release, m.confidence, out)?;
                }
            }
        }
        Ok(best)
    }
}

/// The best a group's lookup got, worst first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Best {
    TooLittle,
    None,
    Low,
    Matched,
}

impl Best {
    fn of(confidence: f64) -> Self {
        if confidence >= THRESHOLD {
            Best::Matched
        } else {
            Best::Low
        }
    }
}

/// A matched release, offering values for the fields a Song misses.
struct Found {
    source: Source,
    release_id: String,
    release_title: String,
    confidence: f64,
}

impl Found {
    fn new(source: Source, release: &Release, confidence: f64) -> Self {
        Self {
            source,
            release_id: release.id.clone(),
            release_title: release.title.clone(),
            confidence,
        }
    }

    fn offer(&self, to: &mut Vec<Suggested>, song: &GroupSong, field: Field, value: &str) {
        self.offer_values(to, song, field, &[value.to_owned()]);
    }

    /// Offers `values` for `field` if the Song misses it and nothing is offered yet.
    fn offer_values(
        &self,
        to: &mut Vec<Suggested>,
        song: &GroupSong,
        field: Field,
        values: &[String],
    ) {
        let values: Vec<String> = values
            .iter()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .collect();
        if values.is_empty()
            || !song.missing.contains(&field)
            || to.iter().any(|s| s.field == field)
        {
            return;
        }
        to.push(Suggested {
            field,
            values,
            source: self.source,
            release_id: self.release_id.clone(),
            release_title: self.release_title.clone(),
            confidence: self.confidence,
            media_type: None,
        });
    }

    fn offer_cover(
        &self,
        to: &mut Vec<Suggested>,
        song: &GroupSong,
        source: Source,
        sha: &str,
        kind: &str,
    ) {
        if !song.missing.contains(&Field::Cover) || to.iter().any(|s| s.field == Field::Cover) {
            return;
        }
        to.push(Suggested {
            field: Field::Cover,
            values: vec![sha.to_owned()],
            source,
            release_id: self.release_id.clone(),
            release_title: self.release_title.clone(),
            confidence: self.confidence,
            media_type: Some(kind.to_owned()),
        });
    }
}

/// A search's answers; none is "not found", kept only for [`cache::NOT_FOUND_TTL_MS`].
fn found<T>(answers: Vec<T>) -> Option<Vec<T>> {
    (!answers.is_empty()).then_some(answers)
}

/// An image's type from its first bytes, for the formats a cover may be.
pub fn media_type(bytes: &[u8]) -> Option<&'static str> {
    Some(match bytes {
        [0xFF, 0xD8, 0xFF, ..] => "image/jpeg",
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [b'G', b'I', b'F', b'8', ..] => "image/gif",
        [b'B', b'M', ..] => "image/bmp",
        [b'I', b'I', 0x2A, 0x00, ..] | [b'M', b'M', 0x00, 0x2A, ..] => "image/tiff",
        _ => return None,
    })
}

/// Characters left as they are in a query value; everything else is percent-encoded.
const QUERY: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.');

/// `text` as a URL query value or path segment, or as a form's name or value.
pub(crate) fn query(text: &str) -> String {
    utf8_percent_encode(text, QUERY).to_string()
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Online lookup's settings, per device in `device.json` under `"lookup"`: never in
/// the Library Database, so the token never travels with a Snapshot.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LookupSettings {
    /// Off until the user turns it on.
    pub enabled: bool,
    /// The user's Discogs personal access token. Discogs is asked only when it is set.
    pub discogs_token: Option<String>,
}

/// Never shows the token, so it can't reach a log.
impl fmt::Debug for LookupSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LookupSettings")
            .field("enabled", &self.enabled)
            .field(
                "discogs_token",
                &self.discogs_token.as_ref().map(|_| "<set>"),
            )
            .finish()
    }
}

const SETTINGS_KEY: &str = "lookup";

impl LookupSettings {
    pub fn load(app: &AppData) -> Result<Self, AppDataError> {
        Ok(app.device_setting(SETTINGS_KEY)?.unwrap_or_default())
    }

    pub fn save(&self, app: &AppData) -> Result<(), AppDataError> {
        app.set_device_setting(SETTINGS_KEY, self)
    }

    /// The token, if one is set (blank counts as none).
    pub fn discogs_token(&self) -> Option<&str> {
        self.discogs_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
    }
}
