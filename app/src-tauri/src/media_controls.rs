//! The OS media controls (docs/spec/queue-and-playback.md, "The OS media controls"):
//! media keys, headphone buttons and the system's Now Playing controls play, pause, skip
//! and seek, and show the Song playing with its artwork.
//!
//! - macOS: MediaPlayer's `MPNowPlayingInfoCenter` and `MPRemoteCommandCenter`, used
//!   directly ([`macos`]).
//! - Windows: the System Media Transport Controls, and Linux: MPRIS over D-Bus, both
//!   through `souvlaki` ([`souvlaki_os`]).
//!
//! One thread, `media-controls`, does all of it. It is woken by the events the UI is
//! told (`queue-event`, `player-event`, `songs-changed`) and by commands from the OS;
//! each time, it reads the Queue, and [`Publisher`] decides what the OS must be told.
//! The position is sent only when it jumps (the OS moves it on by itself while playing),
//! so the thread also looks once a second while something is shown, to catch seeks.
//!
//! Commands from the OS take the same paths as the app's own buttons ([`handle`]), so
//! the UI follows as usual.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use opentransorma_core::library::songs::SongRow;
use opentransorma_core::now_playing::Artwork;
use opentransorma_core::queue::{QueueStatus, SongId};
use tauri::{AppHandle, Emitter, Listener, Manager};

use crate::AppState;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(windows, target_os = "linux"))]
mod souvlaki_os;

/// How far the position may be from where the OS thinks it is before it is sent again.
pub const DRIFT: Duration = Duration::from_millis(1500);

/// How often the position is checked while something is shown.
const LOOK: Duration = Duration::from_secs(1);

/// How far "seek forward" and "seek backward" go when the OS doesn't say.
#[cfg_attr(
    target_os = "macos",
    expect(dead_code, reason = "Windows' and MPRIS's")
)]
pub const SEEK_STEP: Duration = Duration::from_secs(10);

/// What the OS shows for a Song.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub song: SongId,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration: Option<Duration>,
    pub cover: Option<Arc<Cover>>,
}

impl Track {
    /// A Song's Track: its title, else its file name.
    pub fn new(row: &SongRow, cover: Option<Arc<Cover>>) -> Self {
        let title = row
            .title
            .clone()
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| {
                let name = row.rel_path.rsplit('/').next().unwrap_or(&row.rel_path);
                name.to_owned()
            });
        Self {
            song: row.id,
            title,
            artist: row.artist.clone().filter(|a| !a.is_empty()),
            album: row.album.clone().filter(|a| !a.is_empty()),
            duration: row
                .duration_ms
                .and_then(|ms| u64::try_from(ms).ok())
                .map(Duration::from_millis),
            cover,
        }
    }
}

/// A Song's embedded artwork.
#[derive(Debug)]
pub struct Cover {
    /// Such as `image/jpeg`, when the file says.
    #[cfg_attr(
        target_os = "macos",
        expect(dead_code, reason = "macOS reads the data")
    )]
    pub mime_type: Option<String>,
    pub data: Vec<u8>,
    /// Of `data`: changes when the artwork does.
    pub hash: u64,
}

impl Cover {
    pub fn new(artwork: Artwork) -> Self {
        let mut hasher = DefaultHasher::new();
        artwork.data.hash(&mut hasher);
        Self {
            mime_type: artwork.mime_type,
            data: artwork.data,
            hash: hasher.finish(),
        }
    }
}

impl PartialEq for Cover {
    fn eq(&self, other: &Self) -> bool {
        self.hash == other.hash && self.data.len() == other.data.len()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Playing,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Playback {
    pub state: State,
    pub position: Duration,
}

/// What the app is playing, as the OS should see it.
#[derive(Debug, Clone, PartialEq)]
pub struct Now {
    pub track: Track,
    pub playback: Playback,
}

/// What [`Now`] is, given the Queue's current Song and status. Nothing is shown until
/// something has played since the app started (a Queue reopened paused doesn't take the
/// media keys from another app), and nothing once playback stops.
pub fn now(
    track: Option<Track>,
    status: QueueStatus,
    position: Duration,
    has_played: &mut bool,
) -> Option<Now> {
    let state = match status {
        QueueStatus::Playing => {
            *has_played = true;
            State::Playing
        }
        // Waiting for a download: nothing is heard yet.
        QueueStatus::Paused | QueueStatus::Downloading => State::Paused,
        QueueStatus::Stopped => return None,
    };
    if !*has_played {
        return None;
    }
    Some(Now {
        track: track?,
        playback: Playback { state, position },
    })
}

/// What the OS is told.
#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    /// Show this: `track` is set when the Song (or its details or artwork) changed.
    Show {
        track: Option<Track>,
        playback: Playback,
    },
    /// Nothing is playing.
    Clear,
}

/// Decides what the OS must be told, from what it was last told.
#[derive(Debug, Default)]
pub struct Publisher {
    shown: Option<Shown>,
}

#[derive(Debug)]
struct Shown {
    track: Track,
    playback: Playback,
    at: Instant,
}

impl Shown {
    /// Where the OS thinks playback is now: it moves the position on while playing.
    fn position(&self, now: Instant) -> Duration {
        match self.playback.state {
            State::Playing => self.playback.position + now.saturating_duration_since(self.at),
            State::Paused => self.playback.position,
        }
    }
}

impl Publisher {
    /// Whether something is shown.
    pub fn showing(&self) -> bool {
        self.shown.is_some()
    }

    /// What to tell the OS, if anything, now that `seen` is what is playing.
    pub fn update(&mut self, seen: Option<Now>, at: Instant) -> Option<Update> {
        let Some(Now { track, playback }) = seen else {
            return self.shown.take().map(|_| Update::Clear);
        };
        let new_track = match &self.shown {
            Some(shown) if shown.track == track => None,
            _ => Some(track.clone()),
        };
        let moved = match &self.shown {
            Some(shown) => {
                shown.playback.state != playback.state
                    || shown.position(at).abs_diff(playback.position) > DRIFT
            }
            None => true,
        };
        if new_track.is_none() && !moved {
            return None;
        }
        self.shown = Some(Shown {
            track,
            playback,
            at,
        });
        Some(Update::Show {
            track: new_track,
            playback,
        })
    }
}

/// A command from the OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    /// There is no stopping in the app: it pauses.
    Stop,
    SeekTo(Duration),
    /// Windows' fast-forward and rewind, MPRIS's Seek. (macOS's skip and seek commands
    /// would replace next and previous in its controls, so they aren't taken.)
    #[cfg_attr(
        all(target_os = "macos", not(test)),
        expect(dead_code, reason = "Windows' and MPRIS's")
    )]
    SeekBy {
        forward: bool,
        by: Duration,
    },
    /// Bring the window to the front (MPRIS).
    #[cfg_attr(
        all(target_os = "macos", not(test)),
        expect(dead_code, reason = "MPRIS's")
    )]
    Raise,
    /// Quit the app (MPRIS).
    #[cfg_attr(
        all(target_os = "macos", not(test)),
        expect(dead_code, reason = "MPRIS's")
    )]
    Quit,
}

/// The app, as commands from the OS drive it.
pub trait Remote {
    /// `None` when no Library is open.
    fn status(&self) -> Option<QueueStatus>;
    fn position(&self) -> Duration;
    fn duration(&self) -> Option<Duration>;
    fn resume(&self);
    fn pause(&self);
    fn next(&self);
    fn previous(&self);
    fn seek(&self, to: Duration);
    fn raise(&self);
    fn quit(&self);
}

/// Carries out a command from the OS the way the app's own buttons would.
pub fn handle(command: Command, remote: &impl Remote) {
    match command {
        Command::Play => remote.resume(),
        Command::Pause | Command::Stop => remote.pause(),
        Command::Toggle => match remote.status() {
            Some(QueueStatus::Playing | QueueStatus::Downloading) => remote.pause(),
            Some(QueueStatus::Paused | QueueStatus::Stopped) => remote.resume(),
            None => {}
        },
        Command::Next => remote.next(),
        Command::Previous => remote.previous(),
        Command::SeekTo(to) => remote.seek(clamp(to, remote.duration())),
        Command::SeekBy { forward, by } => {
            let at = remote.position();
            let to = if forward {
                at + by
            } else {
                at.saturating_sub(by)
            };
            remote.seek(clamp(to, remote.duration()));
        }
        Command::Raise => remote.raise(),
        Command::Quit => remote.quit(),
    }
}

fn clamp(to: Duration, duration: Option<Duration>) -> Duration {
    duration.map_or(to, |d| to.min(d))
}

/// Shows [`Update`]s in the OS.
pub trait Backend {
    fn show(&mut self, update: &Update);
}

/// Where the OS backends send its commands.
#[derive(Clone)]
pub struct Commands(mpsc::Sender<Signal>);

impl Commands {
    pub fn send(&self, command: Command) {
        let _ = self.0.send(Signal::Command(command));
    }
}

pub enum Signal {
    /// The Queue or the player changed.
    Changed,
    /// Songs' details or artwork may have changed.
    SongsChanged,
    Command(Command),
}

/// Starts the media controls. Call once the [`AppState`] is managed.
pub fn start(app: &AppHandle) {
    let (tx, rx) = mpsc::channel();
    for event in ["queue-event", "player-event"] {
        let tx = tx.clone();
        app.listen(event, move |_| {
            let _ = tx.send(Signal::Changed);
        });
    }
    let songs_tx = tx.clone();
    app.listen("songs-changed", move |_| {
        let _ = songs_tx.send(Signal::SongsChanged);
    });
    let commands = Commands(tx);
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("media-controls".into())
        .spawn(move || {
            let Some(backend) = open(&app, commands) else {
                return;
            };
            run(&app, backend, &rx);
        });
    if let Err(e) = spawned {
        log::warn!("no OS media controls: {e}");
    }
}

#[allow(unused_variables)]
fn open(app: &AppHandle, commands: Commands) -> Option<Box<dyn Backend>> {
    #[cfg(target_os = "macos")]
    return Some(Box::new(macos::NowPlaying::open(app, commands)));
    #[cfg(any(windows, target_os = "linux"))]
    return souvlaki_os::Controls::open(app, commands).map(|c| Box::new(c) as Box<dyn Backend>);
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    None
}

fn run(app: &AppHandle, mut backend: Box<dyn Backend>, signals: &mpsc::Receiver<Signal>) {
    let state = app.state::<Arc<AppState>>().inner().clone();
    let remote = AppRemote { app, state: &state };
    let mut publisher = Publisher::default();
    let mut current = CurrentSong::default();
    let mut has_played = false;
    loop {
        let first = if publisher.showing() {
            match signals.recv_timeout(LOOK) {
                Ok(signal) => Some(signal),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match signals.recv() {
                Ok(signal) => Some(signal),
                Err(_) => return,
            }
        };
        for signal in first.into_iter().chain(signals.try_iter()) {
            match signal {
                Signal::Changed => {}
                Signal::SongsChanged => current.stale = true,
                Signal::Command(command) => handle(command, &remote),
            }
        }
        let (song, status, position) = remote.observe();
        let track = song.and_then(|song| current.track(&state, song));
        let seen = now(track, status, position, &mut has_played);
        if let Some(update) = publisher.update(seen, Instant::now()) {
            backend.show(&update);
        }
    }
}

/// The current Song's [`Track`], read again only when the Song changes or Songs did.
#[derive(Default)]
struct CurrentSong {
    track: Option<Track>,
    stale: bool,
}

impl CurrentSong {
    fn track(&mut self, state: &AppState, song: SongId) -> Option<Track> {
        if self.stale || self.track.as_ref().is_none_or(|t| t.song != song) {
            self.stale = false;
            self.track = state
                .library
                .songs_by_id(vec![song])
                .ok()
                .and_then(|mut rows| rows.pop())
                .map(|row| {
                    let cover = crate::now_playing::artwork(&state.library, song);
                    Track::new(&row, cover.map(|a| Arc::new(Cover::new(a))))
                });
        }
        self.track.clone()
    }
}

/// The app's Queue and player, for commands from the OS.
struct AppRemote<'a> {
    app: &'a AppHandle,
    state: &'a AppState,
}

impl AppRemote<'_> {
    /// The current Song, the Queue's status and the position.
    fn observe(&self) -> (Option<SongId>, QueueStatus, Duration) {
        match self.state.queue.lock().unwrap().as_ref() {
            Some(q) => (
                q.queue().current().map(|e| e.song),
                q.status(),
                Duration::from_millis(q.position_ms()),
            ),
            None => (None, QueueStatus::Stopped, Duration::ZERO),
        }
    }

    fn with_queue(&self, f: impl FnOnce(&mut opentransorma_core::queue::QueueController)) {
        if let Some(q) = self.state.queue.lock().unwrap().as_mut() {
            f(q);
        }
    }
}

impl Remote for AppRemote<'_> {
    fn status(&self) -> Option<QueueStatus> {
        self.state
            .queue
            .lock()
            .unwrap()
            .as_ref()
            .map(|q| q.status())
    }
    fn position(&self) -> Duration {
        self.observe().2
    }
    fn duration(&self) -> Option<Duration> {
        self.state
            .engine
            .status()
            .duration_ms
            .map(Duration::from_millis)
    }
    fn resume(&self) {
        self.with_queue(|q| q.resume());
    }
    fn pause(&self) {
        self.with_queue(|q| q.pause());
    }
    fn next(&self) {
        self.with_queue(|q| q.next());
    }
    fn previous(&self) {
        self.with_queue(|q| q.previous());
    }
    /// As the `seek` command does; then the UI is told to read the position again.
    fn seek(&self, to: Duration) {
        match self.state.engine.seek(to) {
            Ok(()) => {
                let _ = self
                    .app
                    .emit("queue-event", serde_json::json!({ "type": "changed" }));
            }
            Err(e) => log::warn!("couldn't seek from the OS media controls: {e}"),
        }
    }
    fn raise(&self) {
        if let Some(window) = self.app.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
    }
    fn quit(&self) {
        // Goes through `RunEvent::ExitRequested`, which saves and publishes first.
        self.app.exit(0);
    }
}

#[cfg(test)]
mod tests;
