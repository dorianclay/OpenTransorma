//! Sending Plays to the user's Last.fm account (docs/spec/lastfm.md): one way, with the
//! user's own API key.
//!
//! - **The key, secret and session** ([`LastfmSettings`]) are this device's, in
//!   `device.json`. They are [`Secret`]s: no `Debug`, log line, error or [`Status`]
//!   shows one.
//! - **Connecting** ([`connect`]): a sign-in token, a page the user allows access on, then
//!   the session.
//! - **Which Plays** are sent is decided when a Play is made ([`destination`]), never
//!   later. [`Library::record_play_to`](crate::library::Library::record_play_to) keeps it
//!   among the waiting Plays ([`waiting`]) before anything else is written, so a recorded
//!   Play that should be sent is never lost to a crash.
//! - **Sending** ([`sender`]) is one request a step, driven by the app's worker on a
//!   thread of its own; the waiting Plays cover every Library on this device.
//! - **Requests** ([`api`]) are signed forms sent by `POST`, so nothing secret is ever in
//!   an address.

pub mod api;
pub mod connect;
pub mod now_playing;
pub mod sender;
#[cfg(test)]
mod tests;
pub mod waiting;

use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::app_data::{AppData, AppDataError};
use crate::fold::fold;
use crate::library::Play;
use crate::plays::HeardPlay;
use waiting::Waiting;

/// Something Last.fm gave the user or the app that nobody else may see. Shown nowhere:
/// `Debug` hides it, and there is no `Display`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The text itself, to sign or send. Never log it or return it to the UI.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<hidden>")
    }
}

/// The user's own Last.fm API key and its shared secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKey {
    pub key: Secret,
    pub secret: Secret,
}

impl ApiKey {
    /// As pasted, without the spaces around them; `None` if either is empty.
    pub fn new(key: &str, secret: &str) -> Option<Self> {
        let (key, secret) = (key.trim(), secret.trim());
        (!key.is_empty() && !secret.is_empty()).then(|| Self {
            key: Secret::new(key),
            secret: Secret::new(secret),
        })
    }
}

/// Why Last.fm stopped taking Plays until the user does something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Problem {
    /// The session was refused: the user removed the app's access.
    SignIn,
    /// Last.fm doesn't know the API key.
    ApiKey,
    /// The signature was wrong, so the secret is.
    Secret,
    /// Last.fm suspended the API key.
    Suspended,
}

/// An account that is connected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    /// New each time an account is connected, but kept when the same account is
    /// connected again after a [`Problem`]. The waiting Plays carry it, so they can never
    /// go to another account.
    pub id: Uuid,
    pub account: String,
    pub session: Secret,
    /// Unix milliseconds: when the account was connected, or **Send plays** last turned
    /// on again. Plays that started before it aren't sent.
    pub sends_from: i64,
    /// **Send plays**.
    pub send_plays: bool,
    /// **Show what's playing now**.
    #[serde(default)]
    pub show_now_playing: bool,
    #[serde(default)]
    pub problem: Option<Problem>,
}

/// Last.fm's settings on this device: `lastfm` in `device.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LastfmSettings {
    pub key: Option<ApiKey>,
    pub connection: Option<Connection>,
}

const SETTINGS_KEY: &str = "lastfm";

impl LastfmSettings {
    pub fn load(app: &AppData) -> Result<Self, AppDataError> {
        Ok(app.device_setting(SETTINGS_KEY)?.unwrap_or_default())
    }

    /// Changes the settings with no other change in between.
    pub fn update<R>(
        app: &AppData,
        change: impl FnOnce(&mut Self) -> R,
    ) -> Result<R, AppDataError> {
        app.update_device_setting(SETTINGS_KEY, change)
    }

    /// What a request needs, while an account is connected, **Send plays** is on and
    /// nothing needs the user.
    pub(crate) fn sending(&self) -> Option<(&ApiKey, &Connection)> {
        let connection = self.connection.as_ref()?;
        (connection.send_plays && connection.problem.is_none())
            .then_some((self.key.as_ref()?, connection))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LastfmError {
    #[error(transparent)]
    AppData(#[from] AppDataError),
    #[error("couldn't use the plays waiting for Last.fm: {0}")]
    Waiting(#[from] rusqlite::Error),
    #[error("couldn't use the folder of plays waiting for Last.fm: {0}")]
    Io(#[from] std::io::Error),
}

/// What Last.fm is told about a Song, for a Play and for "now playing" alike.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    /// Only when it differs from the Artist sent.
    pub album_artist: Option<String>,
    /// `None` when unknown.
    pub duration_s: Option<u64>,
}

impl Track {
    /// The names to send: the first Artist, and the Album Artist only when it differs.
    /// `None` without a Title or an Artist, which Last.fm requires (and which it forbids
    /// taking from the file name).
    pub fn new(
        artists: &[String],
        title: Option<&str>,
        album: Option<&str>,
        album_artist: Option<&str>,
        duration_ms: u64,
    ) -> Option<Self> {
        fn filled(text: Option<&str>) -> Option<String> {
            let text = text?.trim();
            (!text.is_empty()).then(|| text.to_owned())
        }
        let artist = filled(artists.first().map(String::as_str))?;
        Some(Self {
            title: filled(title)?,
            album: filled(album),
            album_artist: filled(album_artist).filter(|a| fold(a) != fold(&artist)),
            artist,
            duration_s: Some((duration_ms + 500) / 1000).filter(|s| *s > 0),
        })
    }

    pub fn of_play(play: &Play) -> Option<Self> {
        Self::new(
            &play.artists,
            play.title.as_deref(),
            play.album.as_deref(),
            play.album_artist.as_deref(),
            play.duration_ms,
        )
    }
}

/// Where a Play is to be sent: decided once, by [`destination`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Destination {
    connection: Uuid,
}

/// Whether a listening that just became a Play is sent to Last.fm: call it at once, since
/// it goes by whether an account is connected and **Send plays** is on right now. A Play
/// that started before the account was connected, or while **Send plays** was off, isn't
/// sent.
pub fn destination(app: &AppData, heard: &HeardPlay) -> Option<Destination> {
    let settings = LastfmSettings::load(app)
        .inspect_err(|e| log::warn!("couldn't read Last.fm's settings: {e}"))
        .ok()?;
    let connection = settings.connection?;
    (connection.send_plays && heard.started_at >= connection.sends_from).then_some(Destination {
        connection: connection.id,
    })
}

/// Keeps a Play among the waiting ones, unless Last.fm couldn't take it. A failure is
/// logged, not raised: the Play still belongs in Listening History.
pub(crate) fn keep(app: &AppData, to: Destination, play: &Play) {
    let Some(track) = Track::of_play(play) else {
        log::info!("not sending a Play to Last.fm: it has no Title or no Artist");
        return;
    };
    let kept = Waiting::open(app)
        .and_then(|waiting| waiting.add(to.connection, play.id, play.started_at, &track));
    if let Err(e) = kept {
        log::warn!("couldn't keep a Play for Last.fm: {e}");
    }
}

/// What Settings and the top bar show. Holds no secret.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// An API key and secret are saved.
    pub has_key: bool,
    /// The connected account's name.
    pub account: Option<String>,
    pub send_plays: bool,
    pub show_now_playing: bool,
    /// Unix milliseconds.
    pub last_sent_at: Option<i64>,
    /// How many Plays are waiting to be sent.
    pub waiting: u64,
    pub problem: Option<Problem>,
}

pub fn status(app: &AppData, now_ms: i64) -> Result<Status, LastfmError> {
    let settings = LastfmSettings::load(app)?;
    let has_key = settings.key.is_some();
    let Some(connection) = settings.connection else {
        return Ok(Status {
            has_key,
            ..Status::default()
        });
    };
    let waiting = Waiting::open(app)?;
    Ok(Status {
        has_key,
        last_sent_at: waiting.last_sent_at(connection.id)?,
        waiting: waiting.count(connection.id, now_ms)?,
        account: Some(connection.account),
        send_plays: connection.send_plays,
        show_now_playing: connection.show_now_playing,
        problem: connection.problem,
    })
}

/// Turns **Send plays** on or off. Off, nothing is sent and Plays made meanwhile never
/// are; the ones already waiting stay.
pub fn set_send_plays(app: &AppData, on: bool, now_ms: i64) -> Result<(), AppDataError> {
    LastfmSettings::update(app, |s| {
        if let Some(connection) = &mut s.connection {
            // A Song started while it was off stays private, even if it ends after.
            if on && !connection.send_plays {
                connection.sends_from = now_ms;
            }
            connection.send_plays = on;
        }
    })
}

/// Turns showing the playing Song on the user's profile on or off.
pub fn set_show_now_playing(app: &AppData, on: bool) -> Result<(), AppDataError> {
    LastfmSettings::update(app, |s| {
        if let Some(connection) = &mut s.connection {
            connection.show_now_playing = on;
        }
    })
}

/// Forgets the session and drops the waiting Plays; the key and secret are kept.
pub fn disconnect(app: &AppData) -> Result<(), LastfmError> {
    LastfmSettings::update(app, |s| s.connection = None)?;
    Waiting::keep_only(app, None)
}

/// Disconnects, and forgets the key and secret too.
pub fn remove_key(app: &AppData) -> Result<(), LastfmError> {
    LastfmSettings::update(app, |s| *s = LastfmSettings::default())?;
    Waiting::keep_only(app, None)
}

/// Remembers that Last.fm refused a request, unless the user has fixed or changed what it
/// was made with since.
pub(crate) fn note_problem(
    app: &AppData,
    key: &ApiKey,
    used: &Connection,
    problem: Problem,
) -> Result<(), AppDataError> {
    log::warn!("Last.fm refused the app: {problem:?}; not sending until the user fixes it");
    LastfmSettings::update(app, |s| {
        let same_key = s.key.as_ref() == Some(key);
        if let Some(connection) = &mut s.connection
            && same_key
            && connection.session == used.session
        {
            connection.problem = Some(problem);
        }
    })
}
