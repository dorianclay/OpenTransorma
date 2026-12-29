//! Last.fm (docs/spec/lastfm.md): the worker that sends waiting Plays, connecting an
//! account, and thin commands over `opentransorma_core::lastfm`.
//!
//! One thread sends, whatever Library is open, and is woken when a Play is recorded or a
//! setting changes. While an account is being connected, another asks Last.fm whether the
//! user has allowed access, and a third shows the playing Song. None ever holds up the UI, the Library or playback, and
//! nothing waits for them on quitting: a Play leaves the waiting list only once Last.fm
//! has answered.
//!
//! Event: `lastfm-status`, a [`View`], whenever what the UI shows changes. No key, secret,
//! token or session is in it, nor in anything a command returns.

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use opentransorma_core::app_data::AppData;
use opentransorma_core::lastfm::api::{ApiError, Client, Session};
use opentransorma_core::lastfm::connect::{Attempt, ConnectError, Connected, Page, connect};
use opentransorma_core::lastfm::sender::{Sender, Step};
use opentransorma_core::lastfm::{
    self, ApiKey, LastfmSettings, Problem, Status, Track, now_playing,
};
use opentransorma_core::lookup::http::UreqHttp;
use opentransorma_core::plays::Moment;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::reveal::open_page;
use crate::session::LibraryHandle;
use crate::{blocking, err};

/// How long the worker rests at most, so Plays that are too old are given up.
const REST: Duration = Duration::from_secs(60 * 60);

/// How connecting is timed; tests are quicker.
#[derive(Debug, Clone, Copy)]
struct Timing {
    /// How often Last.fm is asked whether access was allowed.
    ask_every: Duration,
    /// The longest wait between two tries while Last.fm can't be reached.
    ask_at_most_every: Duration,
    /// A sign-in token is valid for 60 minutes.
    give_up_after: Duration,
}

const TIMING: Timing = Timing {
    ask_every: Duration::from_secs(5),
    ask_at_most_every: Duration::from_secs(60),
    give_up_after: Duration::from_secs(60 * 60),
};

/// What Settings and the top bar show.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    #[serde(flatten)]
    status: Status,
    /// Last.fm couldn't be reached (or is having trouble): trying again later.
    retrying: bool,
    connecting: Option<ConnectingView>,
    /// Why the last attempt at connecting ended, if it failed.
    connect_error: Option<String>,
}

/// How far connecting an account has got.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "stage",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum ConnectingView {
    /// Checking the key with Last.fm.
    Checking,
    /// Waiting for the user to allow access in the browser.
    Allowing,
    /// Access was allowed for another account than the one these Plays wait for:
    /// connecting it drops them.
    OtherAccount { account: String, waiting: u64 },
}

enum Stage {
    Checking,
    Allowing,
    OtherAccount { session: Session, waiting: u64 },
}

#[derive(Default)]
struct Inner {
    /// The worker has something to look at.
    woken: bool,
    /// The user changed something: don't wait out a delay.
    retry_now: bool,
    retrying: bool,
    /// The attempt under way, by number: one that isn't it any more was cancelled.
    connecting: Option<(u64, Stage)>,
    attempts: u64,
    connect_error: Option<String>,
    /// Counts the Songs to show as playing now: only the last is worth sending.
    songs: u64,
    /// The one to send next.
    now_playing: Option<Track>,
}

type OpenPage = Box<dyn Fn(&Page) -> io::Result<()> + Send + Sync>;
type Announce = Box<dyn Fn(&View) + Send + Sync>;

/// Last.fm in the running app, managed by Tauri.
pub struct Lastfm {
    data: AppData,
    client: Arc<Client>,
    open_page: OpenPage,
    announce: Announce,
    timing: Timing,
    inner: Mutex<Inner>,
    changed: Condvar,
    /// What was last announced. Held while announcing, so an older view never follows a
    /// newer one. Taken before `inner`, never after.
    shown: Mutex<Option<View>>,
}

/// Starts the worker and lets commands reach it.
pub fn start(app: &AppHandle, data: AppData) -> io::Result<Arc<Lastfm>> {
    let handle = app.clone();
    let lastfm = Lastfm::start(
        data,
        Client::new(Arc::new(UreqHttp::new())),
        Box::new(open_page),
        Box::new(move |view| {
            let _ = handle.emit("lastfm-status", view);
        }),
        TIMING,
    )?;
    app.manage(Arc::clone(&lastfm));
    Ok(lastfm)
}

impl Lastfm {
    fn start(
        data: AppData,
        client: Client,
        open_page: OpenPage,
        announce: Announce,
        timing: Timing,
    ) -> io::Result<Arc<Self>> {
        let lastfm = Arc::new(Self {
            data,
            client: Arc::new(client),
            open_page,
            announce,
            timing,
            inner: Mutex::default(),
            changed: Condvar::new(),
            shown: Mutex::default(),
        });
        let me = Arc::clone(&lastfm);
        std::thread::Builder::new()
            .name("lastfm".into())
            .spawn(move || me.send_plays())?;
        let me = Arc::clone(&lastfm);
        std::thread::Builder::new()
            .name("lastfm-now".into())
            .spawn(move || me.show_songs())?;
        Ok(lastfm)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A Play is waiting: send it, unless Last.fm is being given time.
    pub fn wake(&self) {
        self.lock().woken = true;
        self.changed.notify_all();
    }

    /// The user changed something: look at everything again at once.
    fn retry_now(&self) {
        self.lock().retry_now = true;
        self.wake();
    }

    /// The worker.
    fn send_plays(&self) {
        let mut sender = Sender::new(Arc::clone(&self.client));
        loop {
            if std::mem::take(&mut self.lock().retry_now) {
                sender.retry_now();
            }
            let step = sender.step(&self.data, Moment::now());
            self.lock().retrying = sender.is_retrying();
            self.show();
            let rest = match step {
                Step::Again => continue,
                Step::Wait(time) => time.min(REST),
                Step::Idle => REST,
            };
            let mut inner = self
                .changed
                .wait_timeout_while(self.lock(), rest, |i| !i.woken)
                .unwrap_or_else(|e| e.into_inner())
                .0;
            inner.woken = false;
        }
    }

    /// The Song at `path` is playing now: shows it on the user's profile, if that is on.
    /// Never waits.
    pub fn now_playing(self: &Arc<Self>, library: &LibraryHandle, path: PathBuf) {
        let number = {
            let mut inner = self.lock();
            inner.songs += 1;
            inner.now_playing = None;
            inner.songs
        };
        if !now_playing::is_on(&self.data) {
            return;
        }
        let me = Arc::clone(self);
        // The Library may be busy, or closing: then it isn't shown.
        let _ = library.send(move |s| {
            let track = s.library().map(|l| l.lastfm_track(&path));
            let track = match track {
                Some(Ok(track)) => track,
                Some(Err(e)) => return log::warn!("couldn't read the playing Song: {e}"),
                None => None,
            };
            let mut inner = me.lock();
            if inner.songs == number && track.is_some() {
                inner.now_playing = track;
                me.changed.notify_all();
            }
        });
    }

    /// Sends each Song to show as playing now, once.
    fn show_songs(&self) {
        loop {
            let track = self
                .changed
                .wait_while(self.lock(), |i| i.now_playing.is_none())
                .unwrap_or_else(|e| e.into_inner())
                .now_playing
                .take();
            let Some(track) = track else { continue };
            if let Err(e) = now_playing::show(&self.data, &self.client, &track) {
                log::warn!("couldn't use Last.fm's settings: {e}");
            }
            // It may have refused the sign-in or key.
            self.show();
        }
    }

    fn view(&self) -> Result<View, String> {
        let status = lastfm::status(&self.data, now_ms()).map_err(err)?;
        let inner = self.lock();
        Ok(View {
            // Only while there is something to try again.
            retrying: inner.retrying && status.waiting > 0,
            status,
            connecting: inner.connecting.as_ref().map(|(_, stage)| match stage {
                Stage::Checking => ConnectingView::Checking,
                Stage::Allowing => ConnectingView::Allowing,
                Stage::OtherAccount { session, waiting } => ConnectingView::OtherAccount {
                    account: session.account.clone(),
                    waiting: *waiting,
                },
            }),
            connect_error: inner.connect_error.clone(),
        })
    }

    /// Tells the UI what there is to show, if it changed.
    fn show(&self) {
        let mut shown = self.shown.lock().unwrap_or_else(|e| e.into_inner());
        match self.view() {
            Ok(view) if shown.as_ref() != Some(&view) => {
                (self.announce)(&view);
                *shown = Some(view);
            }
            Ok(_) => {}
            Err(e) => log::warn!("couldn't read Last.fm's status: {e}"),
        }
    }

    // ---- Connecting ----

    /// Checks the key (`None` for the saved one) with Last.fm, opens the page where the
    /// user allows access, and starts asking whether they have.
    fn connect(self: &Arc<Self>, new_key: Option<ApiKey>) -> Result<(), String> {
        let settings = LastfmSettings::load(&self.data).map_err(err)?;
        if settings.connection.is_some_and(|c| c.problem.is_none()) {
            return Err("Last.fm is already connected".into());
        }
        let id = {
            let mut inner = self.lock();
            inner.attempts += 1;
            let id = inner.attempts;
            inner.connecting = Some((id, Stage::Checking));
            inner.connect_error = None;
            id
        };
        // An earlier attempt's thread sees it was replaced.
        self.changed.notify_all();
        self.show();
        let attempt = match Attempt::start(&self.client, &self.data, new_key) {
            Ok(attempt) => attempt,
            Err(e) => {
                self.end(id, Some(connect_message(&e)));
                return Ok(());
            }
        };
        // Cancelled meanwhile: don't open the browser after all.
        if !self.reach(id, Stage::Allowing) {
            return Ok(());
        }
        if let Err(e) = (self.open_page)(&attempt.page()) {
            self.end(id, Some(format!("The browser couldn't be opened: {e}")));
            return Ok(());
        }
        let me = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("lastfm-connect".into())
            .spawn(move || me.wait_until_allowed(id, &attempt));
        if let Err(e) = spawned {
            self.end(id, Some(format!("Couldn't wait for Last.fm: {e}")));
        }
        Ok(())
    }

    /// Asks Last.fm every few seconds, until access is allowed, the request runs out or
    /// the attempt is cancelled.
    fn wait_until_allowed(&self, id: u64, attempt: &Attempt) {
        let started = Instant::now();
        let mut pause = self.timing.ask_every;
        loop {
            let inner = self
                .changed
                .wait_timeout_while(self.lock(), pause, |i| is_current(i, id))
                .unwrap_or_else(|e| e.into_inner())
                .0;
            if !is_current(&inner, id) {
                return;
            }
            drop(inner);
            if started.elapsed() >= self.timing.give_up_after {
                return self.end(id, Some(RAN_OUT.into()));
            }
            match attempt.ask(&self.client) {
                Ok(None) => pause = self.timing.ask_every,
                Ok(Some(session)) => return self.allowed(id, session),
                Err(e) if e.is_passing() || matches!(e, ApiError::Unreadable { .. }) => {
                    log::info!("asking Last.fm for access again later: {e}");
                    pause = (pause * 2).min(self.timing.ask_at_most_every);
                }
                Err(e) => return self.end(id, Some(connect_message(&e.into()))),
            }
        }
    }

    /// Access was allowed: connects the account, or asks first when that would drop
    /// another one's Plays.
    fn allowed(&self, id: u64, session: Session) {
        let result = {
            // Held throughout, so cancelling or disconnecting is before or after, never
            // in between.
            let mut inner = self.lock();
            if !is_current(&inner, id) {
                return;
            }
            match connect(&self.data, &session, now_ms(), false) {
                Ok(Connected::WouldDrop { waiting }) => {
                    inner.connecting = Some((id, Stage::OtherAccount { session, waiting }));
                    None
                }
                Ok(Connected::Done) => Some(None),
                Err(e) => Some(Some(e.to_string())),
            }
        };
        match result {
            Some(error) => self.end(id, error),
            None => self.show(),
        }
    }

    /// The user's answer to [`ConnectingView::OtherAccount`]: connect it and drop the
    /// other one's Plays.
    fn confirm_account(&self) -> Result<(), String> {
        let mut inner = self.lock();
        let Some((_, Stage::OtherAccount { session, .. })) = &inner.connecting else {
            return Ok(());
        };
        connect(&self.data, session, now_ms(), true).map_err(err)?;
        inner.connecting = None;
        drop(inner);
        self.retry_now();
        Ok(())
    }

    /// Stops asking, and forgets a sign-in that wasn't confirmed.
    fn cancel(&self) {
        {
            let mut inner = self.lock();
            inner.connecting = None;
            inner.connect_error = None;
        }
        self.changed.notify_all();
    }

    /// Moves the attempt on; `false` if it was cancelled.
    fn reach(&self, id: u64, stage: Stage) -> bool {
        let current = {
            let mut inner = self.lock();
            let current = is_current(&inner, id);
            if current {
                inner.connecting = Some((id, stage));
            }
            current
        };
        self.show();
        current
    }

    /// The attempt is over: connected, or `error` says why not.
    fn end(&self, id: u64, error: Option<String>) {
        {
            let mut inner = self.lock();
            if is_current(&inner, id) {
                inner.connecting = None;
                inner.connect_error = error;
            }
        }
        self.show();
        self.retry_now();
    }

    fn set_send_plays(&self, on: bool) -> Result<(), String> {
        lastfm::set_send_plays(&self.data, on, now_ms()).map_err(err)?;
        self.retry_now();
        Ok(())
    }

    fn set_show_now_playing(&self, on: bool) -> Result<(), String> {
        lastfm::set_show_now_playing(&self.data, on).map_err(err)
    }

    fn disconnect(&self, remove_key: bool) -> Result<(), String> {
        self.cancel();
        {
            let _connecting = self.lock();
            match remove_key {
                true => lastfm::remove_key(&self.data),
                false => lastfm::disconnect(&self.data),
            }
            .map_err(err)?;
        }
        self.retry_now();
        Ok(())
    }
}

fn is_current(inner: &Inner, id: u64) -> bool {
    inner.connecting.as_ref().is_some_and(|(now, _)| *now == id)
}

const RAN_OUT: &str = "The request for access ran out. Connect again to make a new one.";

/// What went wrong with connecting, in plain words.
fn connect_message(e: &ConnectError) -> String {
    let ConnectError::Api(e) = e else {
        return e.to_string();
    };
    match (e.problem(), e) {
        (Some(Problem::ApiKey), _) => {
            "Last.fm doesn't know this API key. Check that all of it was pasted.".into()
        }
        (Some(Problem::Secret), _) => {
            "Last.fm refused the shared secret. Check that all of it was pasted, and that it \
             belongs to this API key."
                .into()
        }
        (Some(Problem::Suspended), _) => {
            "Last.fm has suspended this API key. Write to Last.fm, or use another key.".into()
        }
        (_, ApiError::Refused { code: 4 | 15, .. }) => RAN_OUT.into(),
        (_, e) if e.is_passing() => {
            "Last.fm can't be reached right now. Try again in a while.".into()
        }
        (_, e) => format!("{e}. Try again in a while."),
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

// ---- Commands ------------------------------------------------------------------------

type Shared<'a> = State<'a, Arc<Lastfm>>;

/// Runs `act` off the UI thread, then announces what changed.
async fn acting(
    lastfm: Shared<'_>,
    act: impl FnOnce(&Arc<Lastfm>) -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    let lastfm = Arc::clone(&lastfm);
    blocking(move || {
        let done = act(&lastfm);
        lastfm.show();
        done
    })
    .await
}

#[tauri::command]
pub async fn lastfm_status(lastfm: Shared<'_>) -> Result<View, String> {
    let lastfm = Arc::clone(&lastfm);
    blocking(move || lastfm.view()).await
}

/// Opens Last.fm's page for creating an API key.
#[tauri::command]
pub fn lastfm_open_key_page(lastfm: Shared<'_>) -> Result<(), String> {
    (lastfm.open_page)(&Page::CreateKey).map_err(err)
}

/// Connects an account with the key and secret given, or with the saved ones. How it goes
/// is in the status.
#[tauri::command]
pub async fn lastfm_connect(
    key: Option<String>,
    secret: Option<String>,
    lastfm: Shared<'_>,
) -> Result<(), String> {
    acting(lastfm, move |l| {
        let new_key = match (key, secret) {
            (None, None) => None,
            (key, secret) => Some(
                ApiKey::new(&key.unwrap_or_default(), &secret.unwrap_or_default())
                    .ok_or("Enter both the API key and the shared secret.")?,
            ),
        };
        l.connect(new_key)
    })
    .await
}

#[tauri::command]
pub async fn lastfm_cancel(lastfm: Shared<'_>) -> Result<(), String> {
    acting(lastfm, |l| {
        l.cancel();
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn lastfm_confirm_account(lastfm: Shared<'_>) -> Result<(), String> {
    acting(lastfm, |l| l.confirm_account()).await
}

#[tauri::command]
pub async fn lastfm_set_send_plays(on: bool, lastfm: Shared<'_>) -> Result<(), String> {
    acting(lastfm, move |l| l.set_send_plays(on)).await
}

#[tauri::command]
pub async fn lastfm_set_show_now_playing(on: bool, lastfm: Shared<'_>) -> Result<(), String> {
    acting(lastfm, move |l| l.set_show_now_playing(on)).await
}

/// Forgets the session and drops the waiting Plays; the key and secret are kept.
#[tauri::command]
pub async fn lastfm_disconnect(lastfm: Shared<'_>) -> Result<(), String> {
    acting(lastfm, |l| l.disconnect(false)).await
}

/// Disconnects, and forgets the key and secret too.
#[tauri::command]
pub async fn lastfm_remove_key(lastfm: Shared<'_>) -> Result<(), String> {
    acting(lastfm, |l| l.disconnect(true)).await
}

#[cfg(test)]
mod tests;
