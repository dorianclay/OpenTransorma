//! Last.fm's API (2.0): signed forms by `POST`, answers in JSON. What each answer means
//! for a waiting Play is up to [`sender`](super::sender).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use md5::{Digest, Md5};
use serde_json::Value;

use super::waiting::WaitingPlay;
use super::{ApiKey, Problem, Secret, Track};
use crate::lookup::http::{Http, HttpResponse};
use crate::lookup::limit::RateLimiter;
use crate::lookup::query;

/// Where the API is.
pub const ADDRESS: &str = "https://ws.audioscrobbler.com/2.0/";

/// Last.fm's terms allow 2 requests a second on average.
pub const INTERVAL: Duration = Duration::from_millis(500);

/// The most Plays one request may hold.
pub const MAX_BATCH: usize = 50;

/// Why a request got no usable answer. Never holds anything from the request.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ApiError {
    /// No answer: offline, a timeout, a dropped connection.
    #[error("Last.fm couldn't be reached: {0}")]
    Unreachable(String),
    /// One of Last.fm's own error codes, whatever the HTTP status.
    #[error("Last.fm answered with error {code}")]
    Refused {
        code: i64,
        retry_after: Option<Duration>,
    },
    /// An answer that isn't one of the API's.
    #[error("Last.fm's answer made no sense (HTTP {status})")]
    Unreadable {
        status: u16,
        retry_after: Option<Duration>,
    },
}

impl ApiError {
    pub fn code(&self) -> Option<i64> {
        match self {
            ApiError::Refused { code, .. } => Some(*code),
            _ => None,
        }
    }

    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            ApiError::Unreachable(_) => None,
            ApiError::Refused { retry_after, .. } | ApiError::Unreadable { retry_after, .. } => {
                *retry_after
            }
        }
    }

    /// What the user has to fix, if this is something only they can.
    pub fn problem(&self) -> Option<Problem> {
        match self.code()? {
            9 => Some(Problem::SignIn),
            10 => Some(Problem::ApiKey),
            13 => Some(Problem::Secret),
            26 => Some(Problem::Suspended),
            _ => None,
        }
    }

    /// Last.fm or the network is having trouble, whatever was asked.
    pub fn is_passing(&self) -> bool {
        matches!(
            self,
            ApiError::Unreachable(_)
                | ApiError::Refused {
                    code: 8 | 11 | 16 | 29,
                    ..
                }
        )
    }
}

/// An account that allowed access.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub account: String,
    pub key: Secret,
}

/// Talks to Last.fm, never faster than [`INTERVAL`].
pub struct Client {
    http: Arc<dyn Http>,
    address: String,
    limit: RateLimiter,
}

impl Client {
    pub fn new(http: Arc<dyn Http>) -> Self {
        Self::at(http, ADDRESS, INTERVAL)
    }

    /// A client for another address, for tests with a server on this machine.
    pub fn at(http: Arc<dyn Http>, address: impl Into<String>, interval: Duration) -> Self {
        Self {
            http,
            address: address.into(),
            limit: RateLimiter::new(interval),
        }
    }

    /// A sign-in token, for the page where the user allows access. Valid for an hour.
    pub fn token(&self, key: &ApiKey) -> Result<Secret, ApiError> {
        let answer = self.call("auth.getToken", key, BTreeMap::new())?;
        match answer.body["token"].as_str() {
            Some(token) if !token.is_empty() => Ok(Secret::new(token)),
            _ => Err(answer.unreadable()),
        }
    }

    /// The session for a token whose access the user has allowed; error 14 until then.
    pub fn session(&self, key: &ApiKey, token: &Secret) -> Result<Session, ApiError> {
        let params = BTreeMap::from([("token".to_owned(), token.expose().to_owned())]);
        let answer = self.call("auth.getSession", key, params)?;
        let session = &answer.body["session"];
        match (session["name"].as_str(), session["key"].as_str()) {
            (Some(name), Some(key)) if !name.is_empty() && !key.is_empty() => Ok(Session {
                account: name.to_owned(),
                key: Secret::new(key),
            }),
            _ => Err(answer.unreadable()),
        }
    }

    /// Sends up to [`MAX_BATCH`] Plays. Returns for each, in order, the code it was
    /// ignored with, or 0 if it was accepted.
    pub fn scrobble(
        &self,
        key: &ApiKey,
        session: &Secret,
        plays: &[WaitingPlay],
    ) -> Result<Vec<i64>, ApiError> {
        let mut params = BTreeMap::from([("sk".to_owned(), session.expose().to_owned())]);
        for (i, play) in plays.iter().enumerate() {
            add_track(&mut params, &play.track, &format!("[{i}]"));
            params.insert(
                format!("timestamp[{i}]"),
                play.started_at.div_euclid(1000).to_string(),
            );
        }
        let answer = self.call("track.scrobble", key, params)?;
        let Some(scrobbles) = answer.body.get("scrobbles") else {
            return Err(answer.unreadable());
        };
        // One Play comes as an object, several as a list.
        let listed = match &scrobbles["scrobble"] {
            Value::Array(items) => items.as_slice(),
            Value::Null => &[],
            one => std::slice::from_ref(one),
        };
        // Any the answer doesn't list were taken with the rest: sending them again would
        // only show them twice.
        Ok((0..plays.len())
            .map(|i| {
                listed
                    .get(i)
                    .and_then(|item| number(&item["ignoredMessage"]["code"]))
                    .unwrap_or(0)
            })
            .collect())
    }

    /// Shows a Song as playing now on the user's profile.
    pub fn update_now_playing(
        &self,
        key: &ApiKey,
        session: &Secret,
        track: &Track,
    ) -> Result<(), ApiError> {
        let mut params = BTreeMap::from([("sk".to_owned(), session.expose().to_owned())]);
        add_track(&mut params, track, "");
        self.call("track.updateNowPlaying", key, params).map(drop)
    }

    fn call(
        &self,
        method: &str,
        key: &ApiKey,
        mut params: BTreeMap<String, String>,
    ) -> Result<Answer, ApiError> {
        params.insert("method".into(), method.into());
        params.insert("api_key".into(), key.key.expose().into());
        let signature = signature(&params, &key.secret);
        params.insert("api_sig".into(), signature);
        // `format` is left out of the signature.
        params.insert("format".into(), "json".into());
        let form: Vec<String> = params
            .iter()
            .map(|(name, value)| format!("{}={}", query(name), query(value)))
            .collect();
        self.limit.wait();
        let response = self
            .http
            .post_form(&self.address, &form.join("&"))
            .map_err(|e| ApiError::Unreachable(e.to_string()))?;
        Answer::read(&response)
    }
}

fn add_track(params: &mut BTreeMap<String, String>, track: &Track, index: &str) {
    let mut add = |name: &str, value: &str| {
        params.insert(format!("{name}{index}"), value.to_owned());
    };
    add("artist", &track.artist);
    add("track", &track.title);
    if let Some(album) = &track.album {
        add("album", album);
    }
    if let Some(album_artist) = &track.album_artist {
        add("albumArtist", album_artist);
    }
    if let Some(duration) = track.duration_s {
        add("duration", &duration.to_string());
    }
}

/// The MD5 of every name and value, in ASCII order of the names (so `artist[10]` comes
/// before `artist[1]`), followed by the secret.
fn signature(params: &BTreeMap<String, String>, secret: &Secret) -> String {
    let mut md5 = Md5::new();
    for (name, value) in params {
        md5.update(name);
        md5.update(value);
    }
    md5.update(secret.expose());
    md5.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A successful answer.
struct Answer {
    body: Value,
    status: u16,
    retry_after: Option<Duration>,
}

impl Answer {
    /// Reads the body whatever the HTTP status: a 200 can hold a failure, and a refused
    /// session arrives as a 403.
    fn read(response: &HttpResponse) -> Result<Self, ApiError> {
        let answer = Self {
            body: serde_json::from_slice(&response.body).unwrap_or_default(),
            status: response.status,
            retry_after: response.retry_after.map(Duration::from_secs),
        };
        if let Some(code) = number(&answer.body["error"]) {
            return Err(ApiError::Refused {
                code,
                retry_after: answer.retry_after,
            });
        }
        if !(200..300).contains(&response.status) || !answer.body.is_object() {
            return Err(answer.unreadable());
        }
        Ok(answer)
    }

    fn unreadable(&self) -> ApiError {
        ApiError::Unreadable {
            status: self.status,
            retry_after: self.retry_after,
        }
    }
}

/// A number, which Last.fm writes as either a number or a text.
fn number(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signature_sorts_names_as_ascii_and_ends_with_the_secret() {
        let params = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect()
        };
        // md5("api_keyfakekeyartist[10]Bartist[1]Amethodtrack.scrobblefakesecret")
        let expected: String = Md5::digest(
            "api_keyfakekeyartist[10]Bartist[1]Amethodtrack.scrobblefakesecret".as_bytes(),
        )
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
        let signed = signature(
            &params(&[
                ("method", "track.scrobble"),
                ("artist[1]", "A"),
                ("artist[10]", "B"),
                ("api_key", "fakekey"),
            ]),
            &Secret::new("fakesecret"),
        );
        assert_eq!(signed, expected);
        // MD5 itself, as RFC 1321 gives it for "abc".
        assert_eq!(
            signature(&params(&[("a", "b")]), &Secret::new("c")),
            "900150983cd24fb0d6963f7d28e17f72"
        );
    }
}
