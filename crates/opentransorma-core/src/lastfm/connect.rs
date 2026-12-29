//! Connecting an account: a sign-in token, the page where the user allows access, then
//! asking for the session until they have.

use uuid::Uuid;

use super::api::{ApiError, Client, Session};
use super::waiting::Waiting;
use super::{ApiKey, Connection, LastfmError, LastfmSettings, Problem, Secret};
use crate::app_data::AppData;
use crate::lookup::query;

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    /// Connecting without a key, and none is saved.
    #[error("enter your API key and shared secret first")]
    NoKey,
    /// Last.fm refused the key or the secret, or didn't answer.
    #[error(transparent)]
    Api(#[from] ApiError),
    #[error(transparent)]
    Settings(#[from] LastfmError),
}

/// One attempt at connecting: a token waiting for the user to allow access.
#[derive(Debug, Clone)]
pub struct Attempt {
    key: ApiKey,
    token: Secret,
}

impl Attempt {
    /// Asks for a token with `new_key` (else with the saved key), and saves the key once
    /// Last.fm has taken it.
    pub fn start(
        client: &Client,
        app: &AppData,
        new_key: Option<ApiKey>,
    ) -> Result<Self, ConnectError> {
        let saved = LastfmSettings::load(app).map_err(LastfmError::from)?.key;
        let key = new_key.or(saved).ok_or(ConnectError::NoKey)?;
        let token = client.token(&key)?;
        LastfmSettings::update(app, |s| {
            s.key = Some(key.clone());
            // The key is good now; what is left to fix is the session it needs.
            if let Some(problem) = s.connection.as_mut().and_then(|c| c.problem.as_mut()) {
                *problem = Problem::SignIn;
            }
        })
        .map_err(LastfmError::from)?;
        Ok(Self { key, token })
    }

    /// The page on Last.fm's site where the user allows access.
    pub fn page(&self) -> Page {
        Page::Allow {
            key: self.key.key.clone(),
            token: self.token.clone(),
        }
    }

    /// Asks whether the user has allowed access; `None` while they haven't.
    pub fn ask(&self, client: &Client) -> Result<Option<Session>, ApiError> {
        match client.session(&self.key, &self.token) {
            Ok(session) => Ok(Some(session)),
            Err(e) if e.code() == Some(14) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// How [`connect`] ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Connected {
    Done,
    /// Nothing changed yet: these Plays wait for the account connected before, and would
    /// be dropped.
    WouldDrop {
        waiting: u64,
    },
}

/// Connects the account of `session`. The account connected before (one that needs the
/// user, else there would be no connecting) keeps its waiting Plays if it is the same
/// one; another account's are dropped, but only when `drop_waiting` says the user agreed.
pub fn connect(
    app: &AppData,
    session: &Session,
    now_ms: i64,
    drop_waiting: bool,
) -> Result<Connected, LastfmError> {
    let same = |c: &Connection| c.account.eq_ignore_ascii_case(&session.account);
    let before = LastfmSettings::load(app)?.connection;
    if let Some(other) = before.filter(|c| !same(c)).filter(|_| !drop_waiting) {
        let waiting = Waiting::open(app)?.count(other.id, now_ms)?;
        if waiting > 0 {
            return Ok(Connected::WouldDrop { waiting });
        }
    }
    let id = LastfmSettings::update(app, |s| match &mut s.connection {
        Some(connection) if same(connection) => {
            connection.session = session.key.clone();
            connection.account = session.account.clone();
            connection.problem = None;
            connection.id
        }
        connection => {
            connection
                .insert(Connection {
                    id: Uuid::new_v4(),
                    account: session.account.clone(),
                    session: session.key.clone(),
                    sends_from: now_ms,
                    send_plays: true,
                    show_now_playing: false,
                    problem: None,
                })
                .id
        }
    })?;
    Waiting::keep_only(app, Some(id))?;
    Ok(Connected::Done)
}

/// The only pages the app opens in the browser: Last.fm's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    /// Where the user creates an API key.
    CreateKey,
    /// Where the user allows the app access to their account.
    Allow { key: Secret, token: Secret },
}

impl Page {
    /// Its address, always `https://www.last.fm/…`. Never log it: it can hold the key
    /// and a sign-in token.
    pub fn address(&self) -> String {
        match self {
            Page::CreateKey => "https://www.last.fm/api/account/create".to_owned(),
            Page::Allow { key, token } => format!(
                "https://www.last.fm/api/auth/?api_key={}&token={}",
                query(key.expose()),
                query(token.expose())
            ),
        }
    }
}
