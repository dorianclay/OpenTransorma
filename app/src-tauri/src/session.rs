//! The open Library, owned by a thread of its own.
//!
//! A [`Library`] holds a SQLite connection, which can't be shared between threads, and
//! opening, scanning and publishing can take seconds. So one thread owns it and
//! everything else talks to it through a [`LibraryHandle`]: [`LibraryHandle::send`]
//! for fire-and-forget requests (open a Root Folder, answer a prompt) and
//! [`LibraryHandle::call`] for queries. The UI thread never waits on it.
//!
//! The thread also runs the Library's background services: the lease heartbeat and
//! publishing on a [`Schedule`], the first scan and tag reading, and loudness
//! measurement. Tag reading and measuring run on worker threads of their own and hand
//! their results back here to be recorded.
//!
//! What the user sees is a [`LibraryStatus`], kept in a shared cell (so reading it never
//! waits on this thread) and announced with [`SessionEvent::Status`].

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use opentransorma_core::app_data::AppData;
use opentransorma_core::lastfm;
use opentransorma_core::library::songs::{self, FilePosition, SongLocation, SongRow, Subfolder};
use opentransorma_core::library::{
    Access, DivergenceChoice, Heartbeat, LeaseHeld, LeaseState, Library, LibraryError, LibraryId,
    Opened, PublishOutcome, ReadOnlyReason,
};
use opentransorma_core::loudness::{self, MeasureOutcome};
use opentransorma_core::playback::Loudness;
use opentransorma_core::plays::{HeardPlay, Moment, PlayTracker};
use opentransorma_core::queue::{QueueSong, SongId};
use opentransorma_core::scan::{self, TagBatch, TagProgress, TagReading};
use serde::Serialize;
use uuid::Uuid;

use crate::schedule::{Schedule, WAIT_POLL_INTERVAL};
use crate::song_files::SongLookup;

/// How many Songs one loudness batch measures before looking for more.
const MEASURE_BATCH: usize = 25;

/// What the user should see about the Library.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LibraryStatus {
    /// Starting up: looking for the last Library.
    Starting,
    /// No Library yet: ask for a Root Folder.
    NoLibrary,
    Opening {
        root_folder: PathBuf,
    },
    /// Another device holds the lease: **Open read-only**, **Wait** or **Take over**.
    LeaseHeld {
        root_folder: PathBuf,
        device_name: String,
        /// The holder's last heartbeat, by its own clock (Unix ms): a hint only.
        heartbeat_at: i64,
        /// Its heartbeat hasn't moved for the lease's length (watched on this device).
        probably_stale: bool,
        /// The user chose **Wait**: the lease is being watched.
        waiting: bool,
    },
    Open {
        library_id: LibraryId,
        root_folder: PathBuf,
        /// `None` when open for changes.
        read_only: Option<ReadOnlyView>,
        /// Set when the Snapshot isn't the one expected: **Keep mine** or **Keep theirs**.
        divergence: Option<DivergenceView>,
        activity: Activity,
    },
    /// Opening failed.
    Failed {
        root_folder: Option<PathBuf>,
        message: String,
    },
}

/// Why the open Library is read-only.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "reason",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ReadOnlyView {
    /// Saved by a newer app: ask the user to update.
    NewerSchema { found: u32 },
    /// Opened read-only while another device holds the lease.
    OpenElsewhere { device_name: String },
    /// Another device took over the lease.
    LeaseLost { device_name: String },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DivergenceView {
    pub expected_generation: i64,
    /// The newest other Snapshot, if any is readable: what **Keep theirs** keeps.
    pub theirs: Option<SnapshotView>,
    pub conflicted_copies: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotView {
    pub path: PathBuf,
    pub generation: i64,
    /// Unix ms, by the writer's clock.
    pub written_at: Option<i64>,
}

/// What the open Library is busy with in the background.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Activity {
    Idle,
    /// The fast walk of the Root Folder.
    Scanning,
    ReadingTags {
        progress: TagProgress,
    },
}

/// Something the rest of the app should hear about.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionEvent {
    Status(LibraryStatus),
    /// A Library is open (for changes or read-only): start its Queue.
    Opened(LibraryId),
    /// The Library was closed.
    Closed,
    /// Tag reading moved on.
    TagProgress(TagProgress),
    /// Songs were added or changed: lists should be read again.
    SongsChanged,
    /// A Play was recorded that is to be sent to Last.fm.
    PlayToSend,
}

/// The user's answer to [`LibraryStatus::LeaseHeld`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LeaseChoice {
    OpenReadOnly,
    Wait,
    TakeOver,
    /// Don't open it after all.
    Cancel,
}

/// The user's answer to a divergence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DivergenceAnswer {
    KeepMine,
    KeepTheirs,
}

/// One folder of the Files tree.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderListing {
    /// The Root Folder's name.
    pub root_name: String,
    /// Songs in the folder, its subfolders included.
    pub count: usize,
    /// The folders directly inside, by name, with their Song counts.
    pub subfolders: Vec<Subfolder>,
    /// Songs directly in the folder, listed a page at a time by `folder_page`.
    pub files: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("no library is open")]
    NoLibrary,
    #[error("the library thread has stopped")]
    Gone,
    #[error(transparent)]
    Library(#[from] LibraryError),
    #[error(transparent)]
    Sqlite(#[from] opentransorma_core::library::songs::SqlError),
}

type Job = Box<dyn FnOnce(&mut Session) + Send>;

enum Msg {
    Job(Job),
    /// Close the Library (publishing it and releasing the lease) and stop the thread.
    Shutdown(mpsc::Sender<()>),
}

/// Talks to the Library thread. Cheap to clone.
#[derive(Clone)]
pub struct LibraryHandle {
    tx: mpsc::Sender<Msg>,
    status: Arc<Mutex<LibraryStatus>>,
}

impl LibraryHandle {
    /// Runs `f` on the Library thread, without waiting.
    pub fn send(&self, f: impl FnOnce(&mut Session) + Send + 'static) -> Result<(), SessionError> {
        self.tx
            .send(Msg::Job(Box::new(f)))
            .map_err(|_| SessionError::Gone)
    }

    /// Runs `f` on the Library thread and waits for its answer. Never call it from the
    /// UI thread, nor from the Library thread itself.
    pub fn call<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Session) -> R + Send + 'static,
    ) -> Result<R, SessionError> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.send(move |s| {
            let _ = tx.send(f(s));
        })?;
        rx.recv().map_err(|_| SessionError::Gone)
    }

    /// Runs `f` with the open Library.
    pub fn with_library<R: Send + 'static>(
        &self,
        f: impl FnOnce(&Library) -> Result<R, SessionError> + Send + 'static,
    ) -> Result<R, SessionError> {
        self.call(move |s| f(s.library().ok_or(SessionError::NoLibrary)?))?
    }

    /// The status as last announced. Never waits.
    pub fn status(&self) -> LibraryStatus {
        self.status.lock().unwrap().clone()
    }

    /// Closes the Library and stops the thread, waiting until it has.
    pub fn shutdown(&self) {
        let (tx, rx) = mpsc::channel();
        if self.tx.send(Msg::Shutdown(tx)).is_ok() {
            let _ = rx.recv();
        }
    }

    pub fn open_last(&self) -> Result<(), SessionError> {
        self.send(Session::open_last)
    }

    pub fn open_folder(&self, root_folder: PathBuf) -> Result<(), SessionError> {
        self.send(move |s| s.open_folder(root_folder))
    }

    pub fn answer_lease(&self, choice: LeaseChoice) -> Result<(), SessionError> {
        self.send(move |s| s.answer_lease(choice))
    }

    pub fn answer_divergence(&self, answer: DivergenceAnswer) -> Result<(), SessionError> {
        self.send(move |s| s.answer_divergence(answer))
    }

    pub fn rescan(&self) -> Result<(), SessionError> {
        self.send(Session::rescan)
    }

    /// Songs for the Queue, with their first Artist, in the order given. Songs no
    /// longer in the Library are left out.
    pub fn queue_songs(&self, ids: Vec<SongId>) -> Result<Vec<QueueSong>, SessionError> {
        self.with_library(move |library| {
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                if let Some(row) = songs::song(library, id)? {
                    out.push(QueueSong::new(row.id, row.artist.as_deref()));
                }
            }
            Ok(out)
        })
    }

    pub fn songs_by_id(&self, ids: Vec<SongId>) -> Result<Vec<SongRow>, SessionError> {
        self.with_library(move |library| {
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                out.extend(songs::song(library, id)?);
            }
            Ok(out)
        })
    }

    pub fn folder_listing(&self, folder: String) -> Result<FolderListing, SessionError> {
        self.with_library(move |library| {
            let root = library.root_folder();
            let contents = songs::folder_contents(library, &folder)?;
            Ok(FolderListing {
                root_name: root.file_name().map_or_else(
                    || root.display().to_string(),
                    |n| n.to_string_lossy().into(),
                ),
                count: contents.songs(),
                subfolders: contents.subfolders,
                files: contents.files,
            })
        })
    }

    /// Songs directly in the folder (not in its subfolders), a page at a time.
    pub fn folder_page(
        &self,
        folder: String,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<SongRow>, SessionError> {
        self.with_library(move |library| Ok(songs::list_files(library, &folder, offset, limit)?))
    }

    /// Where a Song is in the Files tree, to show it there.
    pub fn file_position(&self, song: SongId) -> Result<Option<FilePosition>, SessionError> {
        self.with_library(move |library| Ok(songs::file_position(library, song)?))
    }

    /// Every Song directly in the folder, in the order the Files tree lists them.
    pub fn folder_songs(&self, folder: String) -> Result<Vec<QueueSong>, SessionError> {
        self.with_library(move |library| {
            Ok(songs::files_in_folder(library, &folder)?
                .into_iter()
                .map(|(id, artist)| QueueSong::new(id, artist.as_deref()))
                .collect())
        })
    }
}

impl SongLookup for LibraryHandle {
    fn locate(&self, song: SongId) -> Option<(PathBuf, SongLocation)> {
        self.with_library(move |library| {
            Ok(songs::song_location(library, song)?.map(|location| {
                let path = songs::absolute_path(library.root_folder(), &location.rel_path);
                (path, location)
            }))
        })
        .ok()
        .flatten()
    }

    fn loudness(&self, path: &Path) -> Option<Loudness> {
        let path = path.to_owned();
        self.with_library(move |library| {
            let Some(rel_path) = songs::relative_path(library.root_folder(), &path) else {
                return Ok(None);
            };
            let Some(id) = songs::song_at(library, &rel_path)? else {
                return Ok(None);
            };
            Ok(loudness::song_loudness(library, id.0.as_bytes())?)
        })
        .ok()
        .flatten()
    }
}

/// Starts the Library thread. Events are sent to `events`; nothing is opened until
/// asked (see [`LibraryHandle::open_last`]).
/// The [`PlayTracker`] the player-events thread feeds; the Library thread finishes it
/// when the Library closes, so the Song playing then still counts.
pub type SharedPlays = Arc<Mutex<PlayTracker>>;

pub fn start(
    app: AppData,
    events: mpsc::Sender<SessionEvent>,
    plays: SharedPlays,
) -> LibraryHandle {
    let (tx, rx) = mpsc::channel();
    let status = Arc::new(Mutex::new(LibraryStatus::Starting));
    let handle = LibraryHandle {
        tx,
        status: Arc::clone(&status),
    };
    let me = handle.clone();
    std::thread::Builder::new()
        .name("library".into())
        .spawn(move || run(Session::new(app, events, me, plays), rx))
        .expect("failed to start the Library thread");
    handle
}

fn run(mut session: Session, rx: mpsc::Receiver<Msg>) {
    loop {
        let msg = match session.next_wake() {
            Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(msg) => Some(msg),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(msg) => Some(msg),
                Err(_) => break,
            },
        };
        match msg {
            Some(Msg::Job(job)) => job(&mut session),
            Some(Msg::Shutdown(done)) => {
                session.close();
                let _ = done.send(());
                return;
            }
            None => {}
        }
        session.tick(Instant::now());
    }
    session.close();
}

enum State {
    Closed,
    LeaseHeld {
        // Boxed: it is much bigger than the other states.
        held: Box<LeaseHeld>,
        root_folder: PathBuf,
        waiting: bool,
        probably_stale: bool,
        next_poll: Instant,
    },
    Open {
        library: Box<Library>,
        schedule: Schedule,
        activity: Activity,
    },
}

/// The Library thread's state. Its methods run on that thread only.
pub struct Session {
    app: AppData,
    device_id: Option<Uuid>,
    state: State,
    events: mpsc::Sender<SessionEvent>,
    handle: LibraryHandle,
    /// Counts opened Libraries, so results from an earlier one's workers are dropped.
    epoch: u64,
    /// Stops background work (measuring) for the current epoch.
    stop: Arc<AtomicBool>,
    /// Where loudness measurement has got to, by Song id.
    measured_up_to: Option<Vec<u8>>,
    measuring: bool,
    plays: SharedPlays,
    /// Watching the open Library's Root Folder for changes.
    watching: Option<watching::Watching>,
}

impl Session {
    fn new(
        app: AppData,
        events: mpsc::Sender<SessionEvent>,
        handle: LibraryHandle,
        plays: SharedPlays,
    ) -> Self {
        Self {
            app,
            device_id: None,
            state: State::Closed,
            events,
            handle,
            epoch: 0,
            stop: Arc::default(),
            measured_up_to: None,
            measuring: false,
            plays,
            watching: None,
        }
    }

    /// Records a listening that counts as a Play in the open Library. `lastfm` is where
    /// it is to be sent, decided when the listening ended: this can run later, while the
    /// Library is busy.
    pub fn record_play(&self, heard: &HeardPlay, lastfm: Option<lastfm::Destination>) {
        let Some(library) = self.library() else {
            // Paths only at Debug: the log file is for sharing (#168).
            log::warn!("not recording a Play: no Library open");
            log::debug!("not recording a Play of {}", heard.path.display());
            return;
        };
        if let Err(e) = library.record_play_to(&self.app, heard, lastfm) {
            log::warn!("couldn't record a Play: {e}");
            log::debug!("couldn't record a Play of {}", heard.path.display());
        }
        if lastfm.is_some() {
            self.emit(SessionEvent::PlayToSend);
        }
    }

    pub fn library(&self) -> Option<&Library> {
        match &self.state {
            State::Open { library, .. } => Some(&**library),
            _ => None,
        }
    }

    /// Opens the Library opened most recently on this device, if any.
    pub fn open_last(&mut self) {
        let last = match self.app.libraries() {
            Ok(known) => known.into_iter().next(),
            Err(e) => return self.failed(None, e.to_string()),
        };
        let Some(last) = last else {
            return self.set_status(LibraryStatus::NoLibrary);
        };
        self.close();
        self.set_status(LibraryStatus::Opening {
            root_folder: last.root_folder.clone(),
        });
        let opened = Library::open(&self.app, last.library_id);
        self.opened(opened, last.root_folder);
    }

    /// Opens the Library in `root_folder`, making one if it holds none.
    pub fn open_folder(&mut self, root_folder: PathBuf) {
        self.close();
        self.set_status(LibraryStatus::Opening {
            root_folder: root_folder.clone(),
        });
        let opened = match Library::open_folder(&self.app, &root_folder) {
            Err(LibraryError::NotALibrary(_)) => {
                Library::create(&self.app, &root_folder).map(Opened::Library)
            }
            other => other,
        };
        self.opened(opened, root_folder);
    }

    pub fn answer_lease(&mut self, choice: LeaseChoice) {
        let State::LeaseHeld {
            held,
            root_folder,
            probably_stale,
            ..
        } = std::mem::replace(&mut self.state, State::Closed)
        else {
            return;
        };
        match choice {
            LeaseChoice::OpenReadOnly => {
                let opened = (*held).open_read_only().map(Opened::Library);
                self.opened(opened, root_folder);
            }
            LeaseChoice::TakeOver => {
                let opened = (*held).take_over().map(Opened::Library);
                self.opened(opened, root_folder);
            }
            LeaseChoice::Wait => {
                self.state = State::LeaseHeld {
                    held,
                    root_folder,
                    waiting: true,
                    probably_stale,
                    next_poll: Instant::now() + WAIT_POLL_INTERVAL,
                };
                self.announce();
            }
            LeaseChoice::Cancel => {
                drop(held);
                self.set_status(LibraryStatus::NoLibrary);
            }
        }
    }

    pub fn answer_divergence(&mut self, answer: DivergenceAnswer) {
        let State::Open { library, .. } = &mut self.state else {
            return;
        };
        let choice = match answer {
            DivergenceAnswer::KeepMine => DivergenceChoice::KeepOurs,
            DivergenceAnswer::KeepTheirs => {
                match library.divergence().and_then(|d| divergence_view(d).theirs) {
                    Some(theirs) => DivergenceChoice::KeepTheirs(theirs.path),
                    None => {
                        log::warn!("no other Snapshot to keep; keeping this device's");
                        DivergenceChoice::KeepOurs
                    }
                }
            }
        };
        let replaced = matches!(choice, DivergenceChoice::KeepTheirs(_));
        match library.resolve_divergence(choice) {
            Ok(outcome) => self.published(outcome),
            Err(e) => log::warn!("couldn't resolve the divergence: {e}"),
        }
        self.announce();
        if replaced {
            // The working copy is theirs now: look at the Root Folder again.
            self.emit(SessionEvent::SongsChanged);
            self.rescan();
        }
    }

    /// The scan on open, the **Rescan** command, and what the file watcher falls back on:
    /// walk the Root Folder, then read pending and stale Tags in the background.
    pub fn rescan(&mut self) {
        let Some(device_id) = self.device_id() else {
            return;
        };
        let State::Open {
            library, activity, ..
        } = &mut self.state
        else {
            return;
        };
        if library.is_read_only() || *activity != Activity::Idle {
            return;
        }
        *activity = Activity::Scanning;
        self.announce();
        let State::Open { library, .. } = &mut self.state else {
            return;
        };
        match scan::scan(library, device_id) {
            Ok(report) => log::info!(
                "scanned: {} audio files, {} new, {} cloud-only",
                report.audio_files,
                report.new_songs,
                report.cloud_only
            ),
            Err(e) => log::warn!("scan failed: {e}"),
        }
        self.read_tags_now();
    }

    /// Starts reading the Tags of Songs whose Tags are pending or stale.
    fn read_tags_now(&mut self) {
        let State::Open {
            library, activity, ..
        } = &mut self.state
        else {
            return;
        };
        let reading = TagReading::start(library);
        *activity = match &reading {
            Ok(reading) => Activity::ReadingTags {
                progress: reading.progress().clone(),
            },
            Err(_) => Activity::Idle,
        };
        self.emit(SessionEvent::SongsChanged);
        match reading {
            Ok(reading) => {
                self.announce();
                self.emit(SessionEvent::TagProgress(reading.progress().clone()));
                pump_tags(self.handle.clone(), self.epoch, reading);
            }
            Err(e) => {
                log::warn!("couldn't start reading Tags: {e}");
                self.after_tags();
                self.announce();
            }
        }
    }

    /// A batch from the tag readers, or `None` when they have finished. Returns the
    /// reading to carry on with.
    fn tag_batch(
        &mut self,
        epoch: u64,
        mut reading: TagReading,
        batch: Option<TagBatch>,
    ) -> Option<TagReading> {
        if epoch != self.epoch {
            return None;
        }
        let State::Open {
            library, activity, ..
        } = &mut self.state
        else {
            return None;
        };
        let Some(batch) = batch else {
            *activity = Activity::Idle;
            self.emit(SessionEvent::TagProgress(reading.progress().clone()));
            self.after_tags();
            self.announce();
            return None;
        };
        match reading.record(library, batch) {
            Ok(progress) => {
                *activity = Activity::ReadingTags {
                    progress: progress.clone(),
                };
                let progress = progress.clone();
                self.emit(SessionEvent::TagProgress(progress));
                self.emit(SessionEvent::SongsChanged);
                Some(reading)
            }
            Err(e) => {
                log::warn!("couldn't record Tags: {e}");
                *activity = Activity::Idle;
                self.announce();
                None
            }
        }
    }

    /// Once Tags are read: publish what the scan found, then measure loudness.
    fn after_tags(&mut self) {
        if let State::Open { library, .. } = &mut self.state
            && library.has_unpublished_changes()
        {
            match library.publish() {
                Ok(outcome) => self.published(outcome),
                Err(e) => log::warn!("couldn't publish: {e}"),
            }
        }
        self.measure_next();
    }

    /// Starts measuring the next batch of Songs' loudness, unless one is under way.
    fn measure_next(&mut self) {
        let State::Open {
            library, activity, ..
        } = &self.state
        else {
            return;
        };
        if self.measuring || library.is_read_only() || *activity != Activity::Idle {
            return;
        }
        let jobs = match loudness::songs_to_measure(
            library,
            self.measured_up_to.as_deref(),
            MEASURE_BATCH,
        ) {
            Ok(jobs) => jobs,
            Err(e) => return log::warn!("couldn't list Songs to measure: {e}"),
        };
        let Some(last) = jobs.last() else {
            return;
        };
        self.measured_up_to = Some(last.song_id.clone());
        self.measuring = true;
        let (handle, epoch, stop) = (self.handle.clone(), self.epoch, Arc::clone(&self.stop));
        let task = loudness::spawn_measurement(jobs);
        let spawned = std::thread::Builder::new()
            .name("loudness-results".into())
            .spawn(move || {
                for (job, outcome) in task.results().iter() {
                    if stop.load(Ordering::Relaxed) {
                        task.cancel();
                        return;
                    }
                    let MeasureOutcome::Measured(measurement) = outcome else {
                        continue;
                    };
                    let sent = handle.send(move |s| {
                        if let (true, Some(library)) = (s.epoch == epoch, s.library())
                            && let Err(e) =
                                loudness::record_measurement(library, &job.song_id, &measurement)
                        {
                            log::warn!("couldn't store loudness: {e}");
                        }
                    });
                    if sent.is_err() {
                        return;
                    }
                }
                let _ = handle.send(move |s| {
                    if s.epoch == epoch {
                        s.measuring = false;
                        s.measure_next();
                    }
                });
            });
        if spawned.is_err() {
            self.measuring = false;
        }
    }

    /// Runs whatever is due: heartbeat and publish while open, watching the lease
    /// while waiting for it.
    fn tick(&mut self, now: Instant) {
        self.settle_changes(now);
        match &mut self.state {
            State::Open {
                library, schedule, ..
            } => {
                let due = schedule.due(now, library.has_unpublished_changes());
                if due.heartbeat && !library.is_read_only() {
                    match library.heartbeat() {
                        Ok(Heartbeat::Held) => {}
                        Ok(Heartbeat::Lost(holder)) => {
                            log::warn!("another device took over the Library");
                            log::debug!("{} took over the Library", holder.device_name);
                            self.announce();
                        }
                        Err(e) => log::warn!("heartbeat failed: {e}"),
                    }
                }
                let State::Open { library, .. } = &mut self.state else {
                    return;
                };
                if due.publish && !library.is_read_only() {
                    match library.publish() {
                        Ok(outcome) => self.published(outcome),
                        Err(e) => log::warn!("couldn't publish: {e}"),
                    }
                }
            }
            State::LeaseHeld {
                held,
                waiting: true,
                next_poll,
                probably_stale,
                ..
            } if now >= *next_poll => {
                *next_poll = now + WAIT_POLL_INTERVAL;
                match held.poll() {
                    Ok(LeaseState::Free) => {
                        let State::LeaseHeld {
                            held, root_folder, ..
                        } = std::mem::replace(&mut self.state, State::Closed)
                        else {
                            unreachable!()
                        };
                        let opened = held.retry();
                        self.opened(opened, root_folder);
                    }
                    Ok(LeaseState::Held {
                        probably_stale: stale,
                        ..
                    }) => {
                        *probably_stale = stale;
                        self.announce();
                    }
                    Err(e) => log::warn!("couldn't read the lease: {e}"),
                }
            }
            _ => {}
        }
    }

    fn next_wake(&self) -> Option<Instant> {
        match &self.state {
            State::Open {
                schedule, library, ..
            } if !library.is_read_only() => Some(
                self.watch_due()
                    .map_or(schedule.next_wake(), |due| due.min(schedule.next_wake())),
            ),
            State::LeaseHeld {
                waiting: true,
                next_poll,
                ..
            } => Some(*next_poll),
            _ => None,
        }
    }

    /// Closes the open Library, publishing it and releasing the lease.
    pub fn close(&mut self) {
        // The Song playing now was heard in this Library: count it before closing.
        let heard = self.plays.lock().unwrap().finish(Moment::now());
        if let Some(heard) = heard {
            self.record_play(&heard, lastfm::destination(&self.app, &heard));
        }
        self.epoch += 1;
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::default();
        self.measuring = false;
        self.measured_up_to = None;
        self.watching = None;
        match std::mem::replace(&mut self.state, State::Closed) {
            State::Open { library, .. } => {
                match (*library).close() {
                    Ok(Some(PublishOutcome::Diverged(_))) => {
                        log::warn!("closed without publishing: the Snapshot diverged")
                    }
                    Ok(Some(PublishOutcome::LeaseLost(_))) => {
                        log::warn!("closed without publishing: another device holds the lease")
                    }
                    Ok(_) => {}
                    Err(e) => log::warn!("couldn't close the Library cleanly: {e}"),
                }
                self.emit(SessionEvent::Closed);
            }
            State::LeaseHeld { .. } | State::Closed => {}
        }
    }

    fn opened(&mut self, opened: Result<Opened, LibraryError>, root_folder: PathBuf) {
        match opened {
            Ok(Opened::Library(library)) => {
                let id = library.id();
                self.epoch += 1;
                self.state = State::Open {
                    library: Box::new(library),
                    schedule: Schedule::new(Instant::now()),
                    activity: Activity::Idle,
                };
                self.emit(SessionEvent::Opened(id));
                self.start_watching();
                // Announced by the scan (or below, when there is nothing to scan), so
                // the UI never sees an idle Library about to start scanning.
                self.rescan();
                self.announce();
            }
            Ok(Opened::LeaseHeld(held)) => {
                self.state = State::LeaseHeld {
                    held: Box::new(held),
                    root_folder,
                    waiting: false,
                    probably_stale: false,
                    next_poll: Instant::now() + WAIT_POLL_INTERVAL,
                };
                self.announce();
            }
            Err(e) => self.failed(Some(root_folder), e.to_string()),
        }
    }

    /// Publishes now if the open Library has unpublished changes (before the computer
    /// sleeps). `None` when nothing is open for changes or there is nothing to publish.
    pub fn publish_pending(&mut self) -> Option<Result<PublishOutcome, LibraryError>> {
        let State::Open { library, .. } = &mut self.state else {
            return None;
        };
        if library.is_read_only() || !library.has_unpublished_changes() {
            return None;
        }
        let result = library.publish();
        if let Ok(outcome) = &result {
            self.published(outcome.clone());
        }
        Some(result)
    }

    fn published(&mut self, outcome: PublishOutcome) {
        match outcome {
            PublishOutcome::Published { generation } => {
                log::info!("published Snapshot generation {generation}")
            }
            PublishOutcome::UpToDate { .. } => {}
            PublishOutcome::Diverged(_) | PublishOutcome::LeaseLost(_) => self.announce(),
        }
    }

    fn device_id(&mut self) -> Option<Uuid> {
        if self.device_id.is_none() {
            match self.app.device() {
                Ok(device) => self.device_id = Some(device.device_id),
                Err(e) => log::warn!("couldn't read device.json: {e}"),
            }
        }
        self.device_id
    }

    fn failed(&mut self, root_folder: Option<PathBuf>, message: String) {
        log::warn!("couldn't open the Library: {message}");
        self.set_status(LibraryStatus::Failed {
            root_folder,
            message,
        });
    }

    /// Works out the status from the state and announces it.
    fn announce(&mut self) {
        let status = match &self.state {
            State::Closed => return,
            State::LeaseHeld {
                held,
                root_folder,
                waiting,
                probably_stale,
                ..
            } => LibraryStatus::LeaseHeld {
                root_folder: root_folder.clone(),
                device_name: held.holder().device_name.clone(),
                heartbeat_at: held.holder().heartbeat_at,
                probably_stale: *probably_stale,
                waiting: *waiting,
            },
            State::Open {
                library, activity, ..
            } => LibraryStatus::Open {
                library_id: library.id(),
                root_folder: library.root_folder().to_owned(),
                read_only: match library.access() {
                    Access::ReadWrite => None,
                    Access::ReadOnly(reason) => Some(match reason {
                        ReadOnlyReason::NewerSchema { found } => {
                            ReadOnlyView::NewerSchema { found: *found }
                        }
                        ReadOnlyReason::OpenElsewhere { holder } => ReadOnlyView::OpenElsewhere {
                            device_name: holder.device_name.clone(),
                        },
                        ReadOnlyReason::LeaseLost { holder } => ReadOnlyView::LeaseLost {
                            device_name: holder.device_name.clone(),
                        },
                    }),
                },
                divergence: library.divergence().map(divergence_view),
                activity: activity.clone(),
            },
        };
        self.set_status(status);
    }

    fn set_status(&mut self, status: LibraryStatus) {
        let mut current = self.handle.status.lock().unwrap();
        if *current == status {
            return;
        }
        *current = status.clone();
        drop(current);
        self.emit(SessionEvent::Status(status));
    }

    fn emit(&self, event: SessionEvent) {
        let _ = self.events.send(event);
    }
}

fn divergence_view(d: &opentransorma_core::library::Divergence) -> DivergenceView {
    let theirs = d
        .snapshots
        .iter()
        .filter_map(|s| {
            s.meta.as_ref().map(|m| SnapshotView {
                path: s.path.clone(),
                generation: m.generation,
                written_at: m.written_at,
            })
        })
        .max_by_key(|s| s.generation);
    DivergenceView {
        expected_generation: d.expected_generation,
        theirs,
        conflicted_copies: d.conflicted_copies().count(),
    }
}

/// Waits for tag batches on a thread of its own and hands each to the Library thread
/// to record, one at a time.
fn pump_tags(handle: LibraryHandle, epoch: u64, reading: TagReading) {
    let spawned = std::thread::Builder::new()
        .name("tag-batches".into())
        .spawn(move || {
            let mut reading = reading;
            loop {
                let batch = reading.next_batch();
                let finished = batch.is_none();
                let (back, returned) = mpsc::sync_channel(1);
                let sent = handle.send(move |s| {
                    if let Some(reading) = s.tag_batch(epoch, reading, batch) {
                        let _ = back.send(reading);
                    }
                });
                if sent.is_err() || finished {
                    return;
                }
                match returned.recv() {
                    Ok(r) => reading = r,
                    Err(_) => return,
                }
            }
        });
    if let Err(e) = spawned {
        log::warn!("couldn't start the tag-batch thread: {e}");
    }
}

#[cfg(test)]
mod tests;
mod watching;
