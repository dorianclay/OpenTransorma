//! Online lookup of missing Tags and covers (docs/spec/metadata-lookup.md): the
//! background worker and thin commands over `opentransorma_core::lookup`.
//!
//! While Settings' switch is on, a worker thread looks up one group (an Album, or a
//! loose track) at a time: the Songs **Look up…** queued first, then every Song whose
//! lookup is due. The group is made and its result recorded on the Library thread;
//! files are read (for covers) and the services asked on the worker, never on the UI or
//! Library thread. Offline or failing services make it wait and try again, doubling the
//! wait up to half an hour; nothing is reported per Song.
//!
//! Events: `lookup-suggestions-changed` when the stored suggestions change,
//! `lookup-status` when the worker's state does. Accepting returns what the tag
//! editor's `tags_save` takes; nothing here writes a file.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use opentransorma_core::app_data::AppData;
use opentransorma_core::lookup::cache::LookupCache;
use opentransorma_core::lookup::http::UreqHttp;
use opentransorma_core::lookup::{
    self, Endpoints, Lookup, LookupError, LookupSettings, Progress, SuggestionPage,
};
use opentransorma_core::queue::SongId;
use opentransorma_core::tag_editor::FieldChange;
use serde::Serialize;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::session::LibraryHandle;
use crate::{Shared, blocking, err};

/// How long the worker rests when nothing is due, before looking again.
const IDLE: Duration = Duration::from_secs(120);
/// The first wait after a failure; it doubles up to [`MAX_BACKOFF`].
const FIRST_BACKOFF: Duration = Duration::from_secs(30);
const MAX_BACKOFF: Duration = Duration::from_secs(30 * 60);
/// A short rest between groups that needed no request, to stay gentle on the disk
/// and the Library thread.
const BETWEEN_GROUPS: Duration = Duration::from_millis(50);

/// What the worker is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Activity {
    /// The switch is off.
    Off,
    /// Nothing is due (or no Library is open).
    Idle,
    Working,
    /// Offline, or a service is failing or asked us to wait: trying again later.
    Waiting,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LookupStatus {
    pub activity: Activity,
    /// Songs queued by **Look up…**, not yet looked up.
    pub queued: usize,
    /// Discogs refused the token; it isn't asked until the token changes.
    pub discogs_refused: bool,
}

struct Inner {
    requested: VecDeque<SongId>,
    status: LookupStatus,
    woken: bool,
}

/// The worker's shared state, managed by Tauri.
pub struct LookupWorker {
    inner: Mutex<Inner>,
    wake: Condvar,
    /// `None` if the cache couldn't be opened: lookup then never runs.
    lookup: Option<Arc<Lookup>>,
}

impl LookupWorker {
    /// Online lookup itself (its cache and rate limits), shared with the Import page;
    /// `None` if its cache couldn't be opened.
    pub fn lookup(&self) -> Option<Arc<Lookup>> {
        self.lookup.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Wakes the worker now (a setting changed, Songs were queued).
    fn poke(&self) {
        self.lock().woken = true;
        self.wake.notify_all();
    }

    /// Rests up to `timeout`, or until poked. Returns whether it was poked.
    fn rest(&self, timeout: Duration) -> bool {
        let mut inner = self.lock();
        if !inner.woken {
            inner = self
                .wake
                .wait_timeout_while(inner, timeout, |i| !i.woken)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        std::mem::take(&mut inner.woken)
    }

    fn status(&self) -> LookupStatus {
        let inner = self.lock();
        LookupStatus {
            queued: inner.requested.len(),
            ..inner.status.clone()
        }
    }
}

/// Starts the worker and lets commands reach it. Call once, after the app's state is
/// managed.
pub fn start(app: &AppHandle, library: LibraryHandle, data: AppData) {
    let lookup = match LookupCache::open(&data.dir().join("lookup")) {
        Ok(cache) => Some(Arc::new(Lookup::new(
            Arc::new(UreqHttp::new()),
            Endpoints::default(),
            cache,
        ))),
        Err(e) => {
            log::warn!("online lookup is unavailable: its cache couldn't be opened: {e}");
            None
        }
    };
    let worker = Arc::new(LookupWorker {
        inner: Mutex::new(Inner {
            requested: VecDeque::new(),
            status: LookupStatus {
                activity: Activity::Off,
                queued: 0,
                discogs_refused: false,
            },
            woken: false,
        }),
        wake: Condvar::new(),
        lookup: lookup.clone(),
    });
    app.manage(Arc::clone(&worker));
    let Some(lookup) = lookup else {
        return;
    };
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("lookup".into())
        .spawn(move || run(&app, &worker, &lookup, &library, &data));
    if let Err(e) = spawned {
        log::warn!("couldn't start online lookup: {e}");
    }
}

fn set_activity(app: &AppHandle, worker: &LookupWorker, activity: Activity) {
    let changed = {
        let mut inner = worker.lock();
        let changed = inner.status.activity != activity;
        inner.status.activity = activity;
        changed
    };
    if changed {
        let _ = app.emit("lookup-status", worker.status());
    }
}

fn run(
    app: &AppHandle,
    worker: &LookupWorker,
    lookup: &Lookup,
    library: &LibraryHandle,
    data: &AppData,
) {
    let mut backoff = FIRST_BACKOFF;
    loop {
        let settings = LookupSettings::load(data).unwrap_or_default();
        if !settings.enabled {
            set_activity(app, worker, Activity::Off);
            worker.rest(IDLE);
            continue;
        }
        let requested = worker.lock().requested.pop_front();
        let group = match requested {
            Some(song) => library.with_library(move |l| Ok(lookup::group_for(l, song)?)),
            None => library.with_library(|l| Ok(lookup::next_group(l)?)),
        };
        let Ok(Some(mut group)) = group else {
            if requested.is_some() {
                // That Song can't be looked up (Missing, Tags not read…); go on.
                continue;
            }
            set_activity(app, worker, Activity::Idle);
            worker.rest(IDLE);
            continue;
        };
        worker
            .lock()
            .requested
            .retain(|s| !group.songs.iter().any(|g| g.id == *s));
        set_activity(app, worker, Activity::Working);
        group.check_covers();
        let refused = worker.lock().status.discogs_refused;
        let token = settings.discogs_token().filter(|_| !refused);
        let requeue = |worker: &LookupWorker| {
            if let Some(song) = requested {
                worker.lock().requested.push_front(song);
            }
        };
        match lookup.look_up(&group, token) {
            Ok(found) => {
                backoff = FIRST_BACKOFF;
                let asked = found
                    .iter()
                    .any(|o| o.outcome != lookup::Outcome::NothingMissing);
                let recorded =
                    library.with_library(move |l| Ok(lookup::record(l, &group, &found)?));
                match recorded {
                    Ok(true) => {
                        let _ = app.emit("lookup-suggestions-changed", ());
                    }
                    Ok(false) => {}
                    Err(e) => {
                        log::warn!("couldn't store lookup results: {e}");
                        set_activity(app, worker, Activity::Waiting);
                        worker.rest(IDLE);
                        continue;
                    }
                }
                if !asked {
                    worker.rest(BETWEEN_GROUPS);
                }
            }
            Err(LookupError::DiscogsRefused) => {
                // Tried again at once, without Discogs.
                worker.lock().status.discogs_refused = true;
                let _ = app.emit("lookup-status", worker.status());
                requeue(worker);
            }
            Err(LookupError::Busy(pause)) => {
                requeue(worker);
                set_activity(app, worker, Activity::Waiting);
                worker.rest(pause);
            }
            Err(e) => {
                // Offline, a failing service, or the cache: try again later. Never a log
                // line per Song, and never the request (it holds the Tags asked about).
                log::info!("online lookup paused for {backoff:?}: {e}");
                requeue(worker);
                set_activity(app, worker, Activity::Waiting);
                if worker.rest(backoff) {
                    backoff = FIRST_BACKOFF;
                } else {
                    backoff = (backoff * 2).min(MAX_BACKOFF);
                }
            }
        }
    }
}

type Worker<'a> = State<'a, Arc<LookupWorker>>;

/// The settings as Settings shows them: never the token itself.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub enabled: bool,
    pub has_discogs_token: bool,
}

fn view(settings: &LookupSettings) -> SettingsView {
    SettingsView {
        enabled: settings.enabled,
        has_discogs_token: settings.discogs_token().is_some(),
    }
}

#[tauri::command]
pub fn lookup_settings(state: Shared<'_>) -> Result<SettingsView, String> {
    Ok(view(&LookupSettings::load(&state.data).map_err(err)?))
}

/// Turns online lookup on or off, on this device.
#[tauri::command]
pub fn lookup_set_enabled(
    on: bool,
    app: AppHandle,
    state: Shared<'_>,
    worker: Worker<'_>,
) -> Result<SettingsView, String> {
    let mut settings = LookupSettings::load(&state.data).map_err(err)?;
    settings.enabled = on;
    settings.save(&state.data).map_err(err)?;
    if !on {
        set_activity(&app, &worker, Activity::Off);
    }
    worker.poke();
    Ok(view(&settings))
}

/// Sets (or, with none or blank, removes) the Discogs personal access token, kept in
/// this device's `device.json` only. A new token gets the Songs that missed Discogs
/// looked up again.
#[tauri::command]
pub async fn lookup_set_discogs_token(
    token: Option<String>,
    app: AppHandle,
    state: Shared<'_>,
    worker: Worker<'_>,
) -> Result<SettingsView, String> {
    let token = token.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
    let mut settings = LookupSettings::load(&state.data).map_err(err)?;
    let added = token.is_some() && token != settings.discogs_token;
    settings.discogs_token = token;
    settings.save(&state.data).map_err(err)?;
    worker.lock().status.discogs_refused = false;
    if added {
        let library = state.library.clone();
        // Nothing to forget without an open (read-write) Library.
        let _ = blocking(move || {
            library
                .with_library(|l| Ok(lookup::forget_checked_without_discogs(l)?))
                .map_err(err)
        })
        .await;
    }
    let _ = app.emit("lookup-status", worker.status());
    worker.poke();
    Ok(view(&settings))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusView {
    #[serde(flatten)]
    pub status: LookupStatus,
    /// How far through the open Library lookup is; `None` with no Library open.
    pub progress: Option<Progress>,
}

#[tauri::command]
pub async fn lookup_status(state: Shared<'_>, worker: Worker<'_>) -> Result<StatusView, String> {
    let status = worker.status();
    let library = state.library.clone();
    let progress =
        blocking(move || Ok(library.with_library(|l| Ok(lookup::progress(l)?)).ok())).await?;
    Ok(StatusView { status, progress })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Queued {
    pub queued: usize,
    /// Whether lookup is on; when off, nothing is queued.
    pub enabled: bool,
}

/// **Look up…**: looks these Songs (and their Albums) up before anything else. Does
/// nothing while lookup is off.
#[tauri::command]
pub fn lookup_songs(
    songs: Vec<SongId>,
    app: AppHandle,
    state: Shared<'_>,
    worker: Worker<'_>,
) -> Result<Queued, String> {
    let enabled = LookupSettings::load(&state.data).map_err(err)?.enabled;
    if !enabled || worker.lookup.is_none() {
        return Ok(Queued { queued: 0, enabled });
    }
    {
        let mut inner = worker.lock();
        inner.requested.retain(|s| !songs.contains(s));
        for song in songs.iter().rev() {
            inner.requested.push_front(*song);
        }
    }
    let _ = app.emit("lookup-status", worker.status());
    worker.poke();
    Ok(Queued {
        queued: songs.len(),
        enabled,
    })
}

/// A page of the suggestions on offer, by Song path then field.
#[tauri::command]
pub async fn lookup_suggestions(
    offset: usize,
    limit: usize,
    state: Shared<'_>,
) -> Result<SuggestionPage, String> {
    let library = state.library.clone();
    blocking(move || {
        library
            .with_library(move |l| Ok(lookup::suggestions(l, offset, limit)?))
            .map_err(err)
    })
    .await
}

/// An `EditRequest` for one Song, as `tags_save` takes it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveRequest {
    pub songs: Vec<SongId>,
    pub changes: Vec<FieldChange>,
}

/// A pasted cover, as `tags_save` takes it.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum CoverArg {
    Pasted { data: String },
}

/// What to pass `tags_save` (with its write guard and Undo) to accept suggestions for
/// one Song.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptedEdit {
    pub request: SaveRequest,
    pub cover: Option<CoverArg>,
}

/// Accepting suggestions: the edits to save, per Song. Writes nothing; suggestions no
/// longer on offer are left out, and a suggested cover this device no longer has is
/// left out too.
#[tauri::command]
pub async fn lookup_accept(
    ids: Vec<i64>,
    state: Shared<'_>,
    worker: Worker<'_>,
) -> Result<Vec<AcceptedEdit>, String> {
    let library = state.library.clone();
    let lookup = worker.lookup.clone();
    blocking(move || {
        let accepted = library
            .with_library(move |l| Ok(lookup::accept(l, &ids)?))
            .map_err(err)?;
        Ok(accepted
            .into_iter()
            .filter_map(|a| {
                let cover = a
                    .cover
                    .as_deref()
                    .and_then(|sha| lookup.as_ref()?.cache().cover(sha))
                    .map(|bytes| CoverArg::Pasted {
                        data: BASE64.encode(bytes),
                    });
                (!a.changes.is_empty() || cover.is_some()).then(|| AcceptedEdit {
                    request: SaveRequest {
                        songs: vec![a.song],
                        changes: a.changes,
                    },
                    cover,
                })
            })
            .collect())
    })
    .await
}

/// Dismisses suggestions; the same value is never offered again for that Song.
#[tauri::command]
pub async fn lookup_dismiss(
    ids: Vec<i64>,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<usize, String> {
    let library = state.library.clone();
    let n = blocking(move || {
        library
            .with_library(move |l| Ok(lookup::dismiss(l, &ids)?))
            .map_err(err)
    })
    .await?;
    if n > 0 {
        let _ = app.emit("lookup-suggestions-changed", ());
    }
    Ok(n)
}

/// A suggested cover's image bytes; empty when this device doesn't have it.
#[tauri::command]
pub async fn lookup_suggestion_cover(
    id: i64,
    state: Shared<'_>,
    worker: Worker<'_>,
) -> Result<Response, String> {
    let library = state.library.clone();
    let lookup = worker.lookup.clone();
    blocking(move || {
        let sha = library
            .with_library(move |l| Ok(lookup::suggestion_cover(l, id)?))
            .map_err(err)?;
        let bytes = sha
            .and_then(|sha| lookup.as_ref()?.cache().cover(&sha))
            .unwrap_or_default();
        Ok(Response::new(bytes))
    })
    .await
}
