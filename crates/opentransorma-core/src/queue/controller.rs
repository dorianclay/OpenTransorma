//! Drives a [`Player`] through the [`Queue`]: moves on when a Song ends, honours
//! repeat, skips Songs that can't play, waits for Cloud-only Songs, and saves the Queue.
//!
//! The controller is plain data with `&mut self` methods; it starts no threads. Its
//! owner feeds it the player's events ([`QueueController::handle_player_event`]) and
//! download results ([`QueueController::fetch_finished`]).
//!
//! # Cloud-only Songs (docs/spec/queue-and-playback.md, "Playback")
//!
//! Whether a Song's file is here, Cloud-only, downloading or gone is asked of a
//! [`SongFiles`], which also starts downloads. When a Song starts, the next one (two on
//! slow connections) is prefetched. If the next Song isn't downloaded when the current
//! one ends, the controller waits ([`QueueEvent::Downloading`]: show "Downloading…") and
//! plays it once [`QueueController::fetch_finished`] reports it ready. A Song that
//! can't be fetched is skipped with [`QueueEvent::Skipped`]; a Missing Song is skipped
//! and flagged.
//!
//! **Stubbed:** nothing implements [`SongFiles`] for real yet. Resolving a Song id to a
//! path needs the Library Database, and downloading Cloud-only files (and telling a
//! slow connection) needs per-provider work that isn't built. Tests use a fake.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use serde::Serialize;

use super::store::{QueueStore, SavedQueue};
use super::{
    Advance, EntryFlag, EntryId, Queue, QueueEntry, QueueSong, QueueSource, Repeat, ShuffleRng,
    SongId,
};
use crate::app_data::AppDataError;
use crate::playback::{PlayState, Player, PlayerEvent};

/// Where a Song's file stands on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    /// Its contents are on this device: it plays at once.
    Local(PathBuf),
    /// Its contents are only in the cloud, and no download has started.
    CloudOnly,
    /// A download is under way.
    Downloading,
    /// It can't be fetched now (for example, offline).
    Unfetchable(String),
    /// The Song is Missing.
    Missing,
}

/// Finds Songs' files and fetches Cloud-only ones. See the module docs for what is
/// stubbed.
pub trait SongFiles: Send + Sync {
    fn availability(&self, song: SongId) -> Availability;

    /// Starts downloading a Cloud-only Song and returns at once. When it finishes or
    /// fails, the owner calls [`QueueController::fetch_finished`].
    fn start_fetch(&self, song: SongId);

    /// Whether the connection is slow, so two Songs are prefetched instead of one.
    fn slow_connection(&self) -> bool {
        false
    }
}

/// Why a Song was skipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SkipReason {
    /// The Song is Missing (its entry is flagged too).
    Missing,
    /// A Cloud-only Song couldn't be downloaded.
    Unfetchable { message: String },
    /// The file couldn't be played.
    Failed { message: String },
}

/// Something the UI should know about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum QueueEvent {
    /// The Queue, its current entry, shuffle or repeat changed: read it again.
    Changed,
    /// Play replaced the Queue: offer "Queue replaced · Undo".
    Replaced,
    /// A Song started playing.
    NowPlaying { entry: EntryId, song: SongId },
    /// Waiting at the boundary for a Cloud-only Song: show "Downloading…".
    Downloading { entry: EntryId, song: SongId },
    /// A Song was skipped: say so.
    Skipped {
        entry: EntryId,
        song: SongId,
        reason: SkipReason,
    },
    /// Playback reached the end of the Queue and stopped.
    EndOfQueue,
}

/// What the Queue's playback is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum QueueStatus {
    Stopped,
    Playing,
    Paused,
    /// Waiting for the current Song to download.
    Downloading,
}

#[derive(Debug, Clone, PartialEq)]
enum Transport {
    /// Nothing is loaded and resuming starts the current Song from the start.
    Stopped,
    /// The current Song is selected but not loaded: paused at `position_ms`. This is
    /// how the app reopens.
    Cued { position_ms: u64 },
    /// The player has the current Song's file (playing or paused).
    Loaded { path: PathBuf },
    /// Waiting for the current Song to download, then playing it.
    Waiting,
}

/// Plays the Queue through a [`Player`].
pub struct QueueController {
    queue: Queue,
    player: Arc<dyn Player>,
    files: Arc<dyn SongFiles>,
    rng: ShuffleRng,
    store: Option<QueueStore>,
    transport: Transport,
    /// The Song handed to the player to follow the current one without a gap.
    next: Option<(EntryId, PathBuf)>,
    subscribers: Vec<mpsc::Sender<QueueEvent>>,
}

impl QueueController {
    /// A controller with the Queue saved in `store` (if any), reopened paused where it
    /// left off. Nothing plays and no file is touched until the user resumes. A saved
    /// Queue that can't be read is logged and replaced by an empty one.
    pub fn new(
        player: Arc<dyn Player>,
        files: Arc<dyn SongFiles>,
        rng: ShuffleRng,
        store: Option<QueueStore>,
    ) -> Self {
        let saved = store.as_ref().and_then(|s| match s.load() {
            Ok(saved) => saved,
            Err(e) => {
                log::warn!("couldn't reopen the Queue: {e}");
                None
            }
        });
        let (queue, transport) = match saved {
            Some(SavedQueue { queue, position_ms }) if !queue.is_empty() => {
                (queue, Transport::Cued { position_ms })
            }
            _ => (Queue::new(), Transport::Stopped),
        };
        Self {
            queue,
            player,
            files,
            rng,
            store,
            transport,
            next: None,
            subscribers: Vec::new(),
        }
    }

    pub fn queue(&self) -> &Queue {
        &self.queue
    }

    /// Events from now on.
    pub fn subscribe(&mut self) -> mpsc::Receiver<QueueEvent> {
        let (tx, rx) = mpsc::channel();
        self.subscribers.push(tx);
        rx
    }

    pub fn status(&self) -> QueueStatus {
        match &self.transport {
            Transport::Stopped => QueueStatus::Stopped,
            Transport::Cued { .. } => QueueStatus::Paused,
            Transport::Waiting => QueueStatus::Downloading,
            Transport::Loaded { .. } => match self.player.status().state {
                PlayState::Playing => QueueStatus::Playing,
                PlayState::Paused => QueueStatus::Paused,
                PlayState::Stopped => QueueStatus::Stopped,
            },
        }
    }

    /// How far into the current Song playback is.
    pub fn position_ms(&self) -> u64 {
        match &self.transport {
            Transport::Loaded { .. } => self.player.status().position_ms,
            Transport::Cued { position_ms } => *position_ms,
            Transport::Stopped | Transport::Waiting => 0,
        }
    }

    /// The Song that plays when the current one ends, if its file is ready now.
    ///
    /// Gapless playback (#32) can hand this to the engine ahead of time. It comes from
    /// [`Queue::next_index`], the same decision [`PlayerEvent::Ended`] follows.
    pub fn next_song(&self) -> Option<(EntryId, PathBuf)> {
        let next = &self.queue.entries()[self.queue.next_index(Advance::Ended)?];
        match self.files.availability(next.song) {
            Availability::Local(path) => Some((next.id, path)),
            _ => None,
        }
    }

    /// The current Song, playing or not, then the one that plays when it ends (if that
    /// isn't the same one), whether their files are here or not.
    pub fn playing_and_next(&self) -> Vec<SongId> {
        let next = self.queue.next_index(Advance::Ended);
        let mut songs: Vec<SongId> = self
            .queue
            .current()
            .into_iter()
            .chain(next.map(|i| &self.queue.entries()[i]))
            .map(|entry| entry.song)
            .collect();
        songs.dedup();
        songs
    }

    /// Play: replaces the Queue with `list` (in the order shown) and plays the Song at
    /// `start`. Sends [`QueueEvent::Replaced`] so the UI can offer undo.
    pub fn play(&mut self, list: Vec<QueueSong>, start: usize, source: QueueSource) {
        if list.is_empty() {
            return;
        }
        let position = self.position_ms();
        self.queue
            .replace(list, start, source, position, &mut self.rng);
        self.emit(QueueEvent::Replaced);
        self.play_current(0);
    }

    /// Shuffle play: replaces the Queue with `list`, shuffled, and plays it.
    pub fn shuffle_play(&mut self, list: Vec<QueueSong>, source: QueueSource) {
        if list.is_empty() {
            return;
        }
        let position = self.position_ms();
        self.queue
            .shuffle_play(list, source, position, &mut self.rng);
        self.emit(QueueEvent::Replaced);
        self.play_current(0);
    }

    /// Undo for "Queue replaced": brings back the old Queue and plays its Song from
    /// where it was. Returns whether there was anything to undo.
    pub fn undo_replace(&mut self) -> bool {
        match self.queue.undo_replace() {
            Some(position_ms) => {
                self.play_current(position_ms);
                true
            }
            None => false,
        }
    }

    pub fn play_next(&mut self, songs: Vec<QueueSong>) {
        self.edit(|q| q.play_next(songs));
    }

    pub fn add_to_queue(&mut self, songs: Vec<QueueSong>) {
        self.edit(|q| q.add(songs));
    }

    pub fn move_entry(&mut self, entry: EntryId, to: usize) {
        self.edit(|q| {
            q.move_entry(entry, to);
        });
    }

    /// Removes an entry. If it was playing, the Song that takes its place plays.
    pub fn remove(&mut self, entry: EntryId) {
        let was_current = self.queue.current().is_some_and(|e| e.id == entry);
        let was_playing = self.is_playing();
        self.edit(|q| {
            q.remove(entry);
        });
        if was_current {
            self.go_to_current(was_playing);
        }
    }

    /// Plays an entry, played or not.
    pub fn jump_to(&mut self, entry: EntryId) {
        if self.queue.jump_to(entry) {
            self.play_current(0);
        }
    }

    /// Next: moves on (ignoring repeat-one). At the end of the Queue, stops, unless
    /// repeat-all wraps.
    pub fn next(&mut self) {
        let playing = self.is_playing();
        if self.queue.advance(Advance::Skip) {
            self.go_to_current(playing);
        } else {
            self.end_of_queue();
        }
    }

    /// Previous: the entry before, or the start of this Song at the top of the Queue.
    pub fn previous(&mut self) {
        let playing = self.is_playing();
        if self.queue.previous() {
            self.go_to_current(playing);
        } else if let Transport::Loaded { .. } = self.transport {
            let _ = self.player.seek(Duration::ZERO);
        }
    }

    pub fn pause(&mut self) {
        match self.transport {
            Transport::Loaded { .. } => self.player.pause(),
            // Stop waiting; the Song can be resumed later.
            Transport::Waiting => self.transport = Transport::Cued { position_ms: 0 },
            Transport::Stopped | Transport::Cued { .. } => return,
        }
        self.changed();
    }

    /// Resumes, or starts the current Song if nothing is loaded (after reopening, or
    /// after the end of the Queue).
    pub fn resume(&mut self) {
        match self.transport {
            Transport::Loaded { .. } if self.player.status().state == PlayState::Paused => {
                if let Err(e) = self.player.resume() {
                    log::warn!("couldn't resume: {e}");
                }
                self.changed();
            }
            Transport::Loaded { .. } | Transport::Waiting => {}
            Transport::Cued { position_ms } => self.play_current(position_ms),
            Transport::Stopped => self.play_current(0),
        }
    }

    pub fn set_shuffle(&mut self, on: bool) {
        self.queue.set_shuffle(on, &mut self.rng);
        self.changed();
        self.prefetch();
    }

    pub fn set_repeat(&mut self, repeat: Repeat) {
        self.queue.set_repeat(repeat);
        self.changed();
        self.prefetch();
    }

    /// Feeds an event from the player: a Song that ended, or that the player moved on
    /// from without a gap, moves the Queue on.
    pub fn handle_player_event(&mut self, event: &PlayerEvent) {
        match event {
            PlayerEvent::Advanced { from, path } if self.is_loaded(from) => {
                let expected = self.next.take();
                let advanced = self.queue.advance(Advance::Ended);
                match (advanced, self.queue.current().cloned(), expected) {
                    (true, Some(entry), Some((id, next_path)))
                        if entry.id == id && next_path == *path =>
                    {
                        self.transport = Transport::Loaded { path: path.clone() };
                        self.emit(QueueEvent::NowPlaying {
                            entry: entry.id,
                            song: entry.song,
                        });
                        self.changed();
                        self.prefetch();
                    }
                    // The player moved on to something the Queue no longer expects:
                    // play what the Queue says comes next instead.
                    (true, Some(_), _) => self.play_current(0),
                    _ => self.end_of_queue(),
                }
            }
            PlayerEvent::Ended { path } if self.is_loaded(path) => {
                if self.queue.advance(Advance::Ended) {
                    self.play_current(0);
                } else {
                    self.end_of_queue();
                }
            }
            PlayerEvent::Failed { path, message } if self.is_loaded(path) => {
                if let Some(entry) = self.queue.current().cloned() {
                    self.skipped(
                        &entry,
                        SkipReason::Failed {
                            message: message.clone(),
                        },
                    );
                }
                self.skip_on();
            }
            _ => {}
        }
    }

    /// A download started by [`SongFiles::start_fetch`] finished: `Ok` when the file is
    /// now here, `Err` with a message when it couldn't be fetched.
    pub fn fetch_finished(&mut self, song: SongId, result: Result<(), String>) {
        let waiting_for_it = self.transport == Transport::Waiting
            && self.queue.current().is_some_and(|e| e.song == song);
        if !waiting_for_it {
            return;
        }
        match result {
            Ok(()) => self.play_current(0),
            Err(message) => {
                let entry = self.queue.current().cloned().expect("checked above");
                self.skipped(&entry, SkipReason::Unfetchable { message });
                self.skip_on();
            }
        }
    }

    /// Saves the Queue, position, shuffle and repeat. The controller saves after every
    /// change; the app also calls this on quit (and may call it now and then, so the
    /// position survives a crash).
    pub fn save(&self) -> Result<(), AppDataError> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        store.save(&SavedQueue {
            queue: self.queue.clone(),
            position_ms: self.position_ms(),
        })
    }

    fn is_loaded(&self, path: &Path) -> bool {
        matches!(&self.transport, Transport::Loaded { path: p } if p == path)
    }

    fn is_playing(&self) -> bool {
        matches!(
            self.status(),
            QueueStatus::Playing | QueueStatus::Downloading
        )
    }

    /// After moving to a new current entry: plays it if playback was going, otherwise
    /// cues it paused at its start.
    fn go_to_current(&mut self, play: bool) {
        if play {
            self.play_current(0);
        } else {
            self.player.stop();
            self.transport = if self.queue.is_empty() {
                Transport::Stopped
            } else {
                Transport::Cued { position_ms: 0 }
            };
            self.changed();
        }
    }

    /// Plays the current entry from `position_ms`, skipping Songs that can't play.
    fn play_current(&mut self, position_ms: u64) {
        // Whatever happens next (play or stop), the player forgets its next Song.
        self.next = None;
        let first = self.queue.current().map(|e| e.id);
        // Each entry is tried at most once, even under repeat-all.
        for _ in 0..self.queue.len() {
            let entry = self
                .queue
                .current()
                .cloned()
                .expect("the loop needs entries");
            match self.files.availability(entry.song) {
                Availability::Local(path) => match self.play_entry(&path) {
                    Ok(()) => {
                        if Some(entry.id) == first && position_ms > 0 {
                            self.player.pause();
                            let at = Duration::from_millis(position_ms);
                            if let Err(e) = self.player.seek(at) {
                                log::warn!("couldn't return to {position_ms} ms: {e}");
                            }
                            if let Err(e) = self.player.resume() {
                                log::warn!("couldn't resume: {e}");
                            }
                        }
                        self.transport = Transport::Loaded { path };
                        self.emit(QueueEvent::NowPlaying {
                            entry: entry.id,
                            song: entry.song,
                        });
                        self.changed();
                        self.prefetch();
                        return;
                    }
                    Err(e) => self.skipped(
                        &entry,
                        SkipReason::Failed {
                            message: e.to_string(),
                        },
                    ),
                },
                availability @ (Availability::CloudOnly | Availability::Downloading) => {
                    if availability == Availability::CloudOnly {
                        self.files.start_fetch(entry.song);
                    }
                    self.player.stop();
                    self.transport = Transport::Waiting;
                    self.emit(QueueEvent::Downloading {
                        entry: entry.id,
                        song: entry.song,
                    });
                    self.changed();
                    return;
                }
                Availability::Unfetchable(message) => {
                    self.skipped(&entry, SkipReason::Unfetchable { message })
                }
                Availability::Missing => {
                    self.queue.flag(entry.id, EntryFlag::Missing);
                    self.skipped(&entry, SkipReason::Missing);
                }
            }
            if !self.queue.advance(Advance::Skip) {
                break;
            }
        }
        self.end_of_queue();
    }

    /// Plays the current entry's file at the gain mode the Queue calls for.
    fn play_entry(&self, path: &Path) -> Result<(), crate::playback::PlayerError> {
        if let Some(i) = self.queue.current_index() {
            self.player.set_gain_mode(self.queue.gain_mode_at(i));
        }
        self.player.play(path)
    }

    /// Moves past a Song that couldn't play.
    fn skip_on(&mut self) {
        if self.queue.advance(Advance::Skip) {
            self.play_current(0);
        } else {
            self.end_of_queue();
        }
    }

    fn end_of_queue(&mut self) {
        self.player.stop();
        self.transport = Transport::Stopped;
        self.emit(QueueEvent::EndOfQueue);
        self.changed();
    }

    /// Starts downloading the next Song (two on slow connections) if it is Cloud-only,
    /// so the change of Song stays gapless.
    fn prefetch(&self) {
        if !matches!(self.transport, Transport::Loaded { .. }) {
            return;
        }
        let n = if self.files.slow_connection() { 2 } else { 1 };
        for entry in self.queue.lookahead(n) {
            if self.files.availability(entry.song) == Availability::CloudOnly {
                self.files.start_fetch(entry.song);
            }
        }
    }

    fn skipped(&mut self, entry: &QueueEntry, reason: SkipReason) {
        self.emit(QueueEvent::Skipped {
            entry: entry.id,
            song: entry.song,
            reason,
        });
    }

    fn edit(&mut self, f: impl FnOnce(&mut Queue)) {
        let was_empty = self.queue.is_empty();
        f(&mut self.queue);
        if was_empty && !self.queue.is_empty() {
            self.transport = Transport::Cued { position_ms: 0 };
        } else if self.queue.is_empty() {
            self.player.stop();
            self.transport = Transport::Stopped;
        }
        self.changed();
        self.prefetch();
    }

    /// Tells subscribers and saves, and keeps the player's next Song in step.
    fn changed(&mut self) {
        self.arm_next();
        self.emit(QueueEvent::Changed);
        if let Err(e) = self.save() {
            log::warn!("couldn't save the Queue: {e}");
        }
    }

    /// Hands the player the Song that follows the current one (when its file is here),
    /// so the change of Song is gapless. Only tells the player when that changes.
    fn arm_next(&mut self) {
        let want = match self.transport {
            Transport::Loaded { .. } => self.next_song(),
            // play() and stop() make the player forget its next Song.
            _ => {
                self.next = None;
                return;
            }
        };
        if want == self.next {
            return;
        }
        // The engine works out the next Song's gain when it is lined up.
        if want.is_some()
            && let Some(i) = self.queue.next_index(Advance::Ended)
        {
            self.player.set_gain_mode(self.queue.gain_mode_at(i));
        }
        match self
            .player
            .set_next(want.as_ref().map(|(_, p)| p.as_path()))
        {
            Ok(()) => self.next = want,
            Err(e) => {
                // It's skipped with a notice when the Queue gets there.
                log::info!("couldn't line up the next Song: {e}");
                self.next = None;
            }
        }
    }

    fn emit(&mut self, event: QueueEvent) {
        self.subscribers.retain(|s| s.send(event.clone()).is_ok());
    }
}

#[cfg(test)]
mod tests;
