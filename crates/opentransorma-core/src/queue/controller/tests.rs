use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use super::*;
use crate::playback::{GainMode, OutputDevice, PlayerError, PlayerStatus};
use crate::queue::test_support::*;

/// Records what it's asked to do; plays nothing.
struct FakePlayer {
    calls: Mutex<Vec<Call>>,
    state: Mutex<(PlayState, Option<PathBuf>, u64)>,
    refuse: Mutex<Vec<PathBuf>>,
    /// The Song lined up with `set_next`, and every `set_next` call.
    next: Mutex<Option<PathBuf>>,
    set_nexts: Mutex<Vec<Option<PathBuf>>>,
    /// The gain mode last set, and the mode each Song was played or lined up at.
    mode: Mutex<GainMode>,
    modes: Mutex<Vec<(PathBuf, GainMode)>>,
}

#[derive(Debug, Clone, PartialEq)]
enum Call {
    Play(PathBuf),
    Pause,
    Resume,
    Stop,
    Seek(u64),
}

impl Default for FakePlayer {
    fn default() -> Self {
        Self {
            calls: Mutex::default(),
            state: Mutex::new((PlayState::Stopped, None, 0)),
            refuse: Mutex::default(),
            next: Mutex::default(),
            set_nexts: Mutex::default(),
            mode: Mutex::default(),
            modes: Mutex::default(),
        }
    }
}

impl FakePlayer {
    fn calls(&self) -> Vec<Call> {
        std::mem::take(&mut self.calls.lock().unwrap())
    }

    fn plays(&self) -> Vec<PathBuf> {
        self.calls()
            .into_iter()
            .filter_map(|c| match c {
                Call::Play(p) => Some(p),
                _ => None,
            })
            .collect()
    }

    fn set_position(&self, ms: u64) {
        self.state.lock().unwrap().2 = ms;
    }

    fn playing(&self) -> Option<PathBuf> {
        self.state.lock().unwrap().1.clone()
    }

    /// The Song lined up to follow the current one.
    fn next(&self) -> Option<PathBuf> {
        self.next.lock().unwrap().clone()
    }

    fn modes(&self) -> Vec<(PathBuf, GainMode)> {
        std::mem::take(&mut self.modes.lock().unwrap())
    }

    fn set_nexts(&self) -> Vec<Option<PathBuf>> {
        std::mem::take(&mut self.set_nexts.lock().unwrap())
    }

    /// Moves on to the lined-up Song without a gap, as the engine would.
    fn advance(&self) -> PlayerEvent {
        let from = self.playing().expect("something playing");
        let path = self.next.lock().unwrap().take().expect("a next Song");
        *self.state.lock().unwrap() = (PlayState::Playing, Some(path.clone()), 0);
        PlayerEvent::Advanced { from, path }
    }

    /// Ends the playing Song, as the engine would.
    fn end(&self) -> PlayerEvent {
        let path = self.playing().expect("something playing");
        *self.state.lock().unwrap() = (PlayState::Stopped, None, 0);
        PlayerEvent::Ended { path }
    }
}

impl Player for FakePlayer {
    fn play(&self, path: &Path) -> Result<(), PlayerError> {
        self.calls.lock().unwrap().push(Call::Play(path.to_owned()));
        let mode = *self.mode.lock().unwrap();
        self.modes.lock().unwrap().push((path.to_owned(), mode));
        if self.refuse.lock().unwrap().iter().any(|p| p == path) {
            return Err(PlayerError::Unsupported("damaged".into()));
        }
        *self.state.lock().unwrap() = (PlayState::Playing, Some(path.to_owned()), 0);
        *self.next.lock().unwrap() = None;
        Ok(())
    }
    fn set_next(&self, path: Option<&Path>) -> Result<(), PlayerError> {
        let path = path.map(Path::to_owned);
        self.set_nexts.lock().unwrap().push(path.clone());
        if let Some(p) = &path {
            let mode = *self.mode.lock().unwrap();
            self.modes.lock().unwrap().push((p.clone(), mode));
        }
        if self.state.lock().unwrap().0 != PlayState::Stopped {
            *self.next.lock().unwrap() = path;
        }
        Ok(())
    }
    fn pause(&self) {
        self.calls.lock().unwrap().push(Call::Pause);
        let mut s = self.state.lock().unwrap();
        if s.0 == PlayState::Playing {
            s.0 = PlayState::Paused;
        }
    }
    fn resume(&self) -> Result<(), PlayerError> {
        self.calls.lock().unwrap().push(Call::Resume);
        let mut s = self.state.lock().unwrap();
        if s.0 == PlayState::Paused {
            s.0 = PlayState::Playing;
        }
        Ok(())
    }
    fn stop(&self) {
        self.calls.lock().unwrap().push(Call::Stop);
        *self.state.lock().unwrap() = (PlayState::Stopped, None, 0);
        *self.next.lock().unwrap() = None;
    }
    fn seek(&self, position: Duration) -> Result<(), PlayerError> {
        let ms = position.as_millis() as u64;
        self.calls.lock().unwrap().push(Call::Seek(ms));
        self.state.lock().unwrap().2 = ms;
        Ok(())
    }
    fn set_volume(&self, _: f32) {}
    fn set_gain_mode(&self, mode: GainMode) {
        *self.mode.lock().unwrap() = mode;
    }
    fn status(&self) -> PlayerStatus {
        let s = self.state.lock().unwrap();
        PlayerStatus {
            state: s.0,
            path: s.1.clone(),
            position_ms: s.2,
            duration_ms: None,
            volume: 1.0,
            output_device: None,
        }
    }
    fn output_devices(&self) -> Result<Vec<OutputDevice>, PlayerError> {
        Ok(Vec::new())
    }
    fn set_output_device(&self, _: Option<&str>) -> Result<(), PlayerError> {
        Ok(())
    }
    fn subscribe(&self) -> mpsc::Receiver<PlayerEvent> {
        mpsc::channel().1
    }
}

/// Every Song is local at `/music/<n>.flac` unless told otherwise.
#[derive(Default)]
struct FakeFiles {
    overrides: Mutex<HashMap<SongId, Availability>>,
    fetches: Mutex<Vec<SongId>>,
    slow: bool,
}

impl FakeFiles {
    fn set(&self, song: u8, availability: Availability) {
        self.overrides
            .lock()
            .unwrap()
            .insert(id(song), availability);
    }

    fn fetches(&self) -> Vec<u8> {
        std::mem::take(&mut *self.fetches.lock().unwrap())
            .into_iter()
            .map(n)
            .collect()
    }
}

impl SongFiles for FakeFiles {
    fn availability(&self, song: SongId) -> Availability {
        self.overrides
            .lock()
            .unwrap()
            .get(&song)
            .cloned()
            .unwrap_or_else(|| Availability::Local(path(n(song))))
    }
    fn start_fetch(&self, song: SongId) {
        self.fetches.lock().unwrap().push(song);
        self.set(n(song), Availability::Downloading);
    }
    fn slow_connection(&self) -> bool {
        self.slow
    }
}

fn id(n: u8) -> SongId {
    song(n, "").song
}

fn path(n: u8) -> PathBuf {
    PathBuf::from(format!("/music/{n}.flac"))
}

struct Fixture {
    player: Arc<FakePlayer>,
    files: Arc<FakeFiles>,
    controller: QueueController,
    events: mpsc::Receiver<QueueEvent>,
}

impl Fixture {
    fn new() -> Self {
        Self::with(FakeFiles::default(), None)
    }

    fn with(files: FakeFiles, store: Option<QueueStore>) -> Self {
        let player = Arc::new(FakePlayer::default());
        let files = Arc::new(files);
        let mut controller =
            QueueController::new(player.clone(), files.clone(), ShuffleRng::seeded(5), store);
        let events = controller.subscribe();
        Self {
            player,
            files,
            controller,
            events,
        }
    }

    /// Events so far, without the many `Changed`s.
    fn events(&self) -> Vec<QueueEvent> {
        self.events
            .try_iter()
            .filter(|e| *e != QueueEvent::Changed)
            .collect()
    }

    fn advance(&mut self) {
        let event = self.player.advance();
        self.controller.handle_player_event(&event);
    }

    fn end_song(&mut self) {
        let event = self.player.end();
        self.controller.handle_player_event(&event);
    }

    fn current(&self) -> u8 {
        n(self.controller.queue().current().unwrap().song)
    }
}

#[test]
fn play_starts_the_chosen_song_and_offers_undo() {
    let mut f = Fixture::new();
    f.controller.play(songs(3), 1, album());

    assert_eq!(f.player.plays(), [path(2)]);
    assert_eq!(f.controller.status(), QueueStatus::Playing);
    let events = f.events();
    assert_eq!(events[0], QueueEvent::Replaced);
    assert!(matches!(events[1], QueueEvent::NowPlaying { .. }));
}

#[test]
fn songs_play_at_album_gain_only_from_an_album_in_album_order() {
    let mut f = Fixture::new();
    let folder = QueueSource::Folder { path: "x".into() };
    f.controller.play(songs(2), 0, folder);
    assert_eq!(
        f.player.modes(),
        [(path(1), GainMode::Track), (path(2), GainMode::Track)]
    );

    // From an Album: this Song and the one lined up after it play at album gain,
    // but a Song added with Add to Queue doesn't.
    f.controller.play(songs(2), 0, album());
    f.controller.add_to_queue(vec![song(9, "x")]);
    f.advance();
    assert_eq!(
        f.player.modes(),
        [
            (path(1), GainMode::Album),
            (path(2), GainMode::Album),
            (path(9), GainMode::Track),
        ]
    );

    // Shuffled, an Album isn't in album order.
    f.controller.play(songs(3), 0, album());
    f.player.modes();
    f.controller.set_shuffle(true);
    f.controller.next();
    assert!(f.player.modes().iter().all(|(_, m)| *m == GainMode::Track));
}

#[test]
fn undo_plays_the_old_song_from_where_it_was() {
    let mut f = Fixture::new();
    f.controller.play(songs(3), 1, album());
    f.player.set_position(42_000);
    f.controller.play(vec![song(9, "x")], 0, album());
    f.player.calls();

    assert!(f.controller.undo_replace());
    assert_eq!(
        f.player.calls(),
        [
            Call::Play(path(2)),
            Call::Pause,
            Call::Seek(42_000),
            Call::Resume
        ]
    );
    assert_eq!(f.current(), 2);
}

#[test]
fn when_a_song_ends_the_next_one_plays() {
    let mut f = Fixture::new();
    f.controller.play(songs(3), 0, album());
    f.player.calls();
    f.end_song();
    assert_eq!(f.player.plays(), [path(2)]);
    assert_eq!(f.current(), 2);
}

#[test]
fn playback_stops_at_the_end_of_the_queue() {
    let mut f = Fixture::new();
    f.controller.play(songs(2), 1, album());
    f.player.calls();
    f.end_song();

    assert!(f.player.plays().is_empty());
    assert_eq!(f.controller.status(), QueueStatus::Stopped);
    assert!(f.events().contains(&QueueEvent::EndOfQueue));
    // Play again starts the last Song over.
    f.controller.resume();
    assert_eq!(f.player.plays(), [path(2)]);
}

#[test]
fn repeat_all_wraps_and_repeat_one_replays() {
    let mut f = Fixture::new();
    f.controller.play(songs(2), 1, album());
    f.controller.set_repeat(Repeat::All);
    f.player.calls();
    f.end_song();
    assert_eq!(f.player.plays(), [path(1)]);

    f.controller.set_repeat(Repeat::One);
    f.end_song();
    f.end_song();
    assert_eq!(f.player.plays(), [path(1), path(1)]);
    // Next moves on even under repeat-one.
    f.controller.next();
    assert_eq!(f.player.plays(), [path(2)]);
}

#[test]
fn the_next_song_is_lined_up_for_gapless_playback() {
    let mut f = Fixture::new();
    f.controller.play(songs(3), 0, album());
    assert_eq!(f.player.next(), Some(path(2)));

    f.player.calls();
    f.events();
    f.advance();

    // The player moved on by itself: nothing is played again.
    assert!(f.player.plays().is_empty());
    assert_eq!(f.current(), 2);
    assert!(matches!(f.events()[..], [QueueEvent::NowPlaying { .. }]));
    assert_eq!(f.player.next(), Some(path(3)));

    f.advance();
    assert_eq!(f.current(), 3);
    assert_eq!(f.player.next(), None, "nothing follows the last Song");
}

#[test]
fn editing_the_queue_lines_up_the_new_next_song() {
    let mut f = Fixture::new();
    f.controller.play(songs(3), 0, album());
    f.player.set_nexts();

    f.controller.play_next(vec![song(9, "")]);
    assert_eq!(f.player.next(), Some(path(9)));

    // Changes that don't affect the next Song don't touch the player.
    f.controller.add_to_queue(vec![song(8, "")]);
    assert_eq!(f.player.set_nexts(), [Some(path(9))]);

    f.controller.set_repeat(Repeat::One);
    assert_eq!(f.player.next(), Some(path(1)));
    f.advance();
    assert_eq!(f.current(), 1);
}

#[test]
fn an_unexpected_advance_plays_what_the_queue_says() {
    let mut f = Fixture::new();
    f.controller.play(songs(3), 0, album());
    f.player.calls();
    // The player moved on to a Song the Queue never lined up.
    f.controller.handle_player_event(&PlayerEvent::Advanced {
        from: path(1),
        path: path(7),
    });
    assert_eq!(f.player.plays(), [path(2)]);
    assert_eq!(f.current(), 2);
}

#[test]
fn stale_events_are_ignored() {
    let mut f = Fixture::new();
    f.controller.play(songs(3), 0, album());
    f.player.calls();
    f.controller
        .handle_player_event(&PlayerEvent::Ended { path: path(3) });
    assert!(f.player.plays().is_empty());
    assert_eq!(f.current(), 1);
}

#[test]
fn next_and_previous_while_paused_stay_paused() {
    let mut f = Fixture::new();
    f.controller.play(songs(3), 0, album());
    f.controller.pause();
    f.player.calls();
    f.controller.next();
    assert!(f.player.plays().is_empty());
    assert_eq!(f.current(), 2);
    assert_eq!(f.controller.status(), QueueStatus::Paused);
    f.controller.previous();
    assert_eq!(f.current(), 1);
    f.controller.resume();
    assert_eq!(f.player.plays(), [path(1)]);
}

#[test]
fn clicking_a_played_song_plays_it() {
    let mut f = Fixture::new();
    f.controller.play(songs(3), 2, album());
    let first = f.controller.queue().entries()[0].id;
    f.player.calls();
    f.controller.jump_to(first);
    assert_eq!(f.player.plays(), [path(1)]);
}

#[test]
fn a_missing_song_is_skipped_and_flagged() {
    let files = FakeFiles::default();
    files.set(2, Availability::Missing);
    let mut f = Fixture::with(files, None);
    f.controller.play(songs(3), 0, album());
    f.player.calls();
    f.events();

    f.end_song();

    assert_eq!(f.player.plays(), [path(3)]);
    let entry = &f.controller.queue().entries()[1];
    assert_eq!(entry.flag, Some(EntryFlag::Missing));
    assert!(f.events().contains(&QueueEvent::Skipped {
        entry: entry.id,
        song: id(2),
        reason: SkipReason::Missing
    }));
}

#[test]
fn a_song_that_fails_to_play_is_skipped_with_a_notice() {
    let mut f = Fixture::new();
    f.player.refuse.lock().unwrap().push(path(1));
    f.controller.play(songs(2), 0, album());
    assert_eq!(f.player.plays(), [path(1), path(2)]);
    assert!(f.events().iter().any(|e| matches!(
        e,
        QueueEvent::Skipped {
            reason: SkipReason::Failed { .. },
            ..
        }
    )));

    // A Song failing midway moves on too.
    f.player.refuse.lock().unwrap().clear();
    f.controller.play(songs(2), 0, album());
    f.player.calls();
    f.controller.handle_player_event(&PlayerEvent::Failed {
        path: path(1),
        message: "bad".into(),
    });
    assert_eq!(f.player.plays(), [path(2)]);
}

#[test]
fn when_nothing_can_play_playback_stops_instead_of_looping() {
    let files = FakeFiles::default();
    for i in 1..=3 {
        files.set(i, Availability::Missing);
    }
    let mut f = Fixture::with(files, None);
    f.controller.set_repeat(Repeat::All);
    f.controller.play(songs(3), 0, album());
    assert!(f.player.plays().is_empty());
    assert_eq!(f.controller.status(), QueueStatus::Stopped);
    assert!(f.events().contains(&QueueEvent::EndOfQueue));
}

#[test]
fn when_a_song_starts_the_next_cloud_only_song_is_prefetched() {
    let files = FakeFiles::default();
    files.set(2, Availability::CloudOnly);
    files.set(3, Availability::CloudOnly);
    let mut f = Fixture::with(files, None);
    f.controller.play(songs(3), 0, album());
    assert_eq!(f.files.fetches(), [2]);
}

#[test]
fn on_a_slow_connection_two_songs_are_prefetched() {
    let files = FakeFiles {
        slow: true,
        ..FakeFiles::default()
    };
    files.set(2, Availability::CloudOnly);
    files.set(3, Availability::CloudOnly);
    let mut f = Fixture::with(files, None);
    f.controller.play(songs(3), 0, album());
    assert_eq!(f.files.fetches(), [2, 3]);
}

#[test]
fn a_song_still_downloading_is_waited_for_at_the_boundary() {
    let files = FakeFiles::default();
    files.set(2, Availability::CloudOnly);
    let mut f = Fixture::with(files, None);
    f.controller.play(songs(3), 0, album());
    f.player.calls();
    f.events();

    f.end_song();

    assert!(f.player.plays().is_empty());
    assert_eq!(f.controller.status(), QueueStatus::Downloading);
    let entry = f.controller.queue().entries()[1].id;
    assert_eq!(f.events(), [QueueEvent::Downloading { entry, song: id(2) }]);

    // A different Song's download doesn't end the wait.
    f.controller.fetch_finished(id(3), Ok(()));
    assert!(f.player.plays().is_empty());

    f.files.set(2, Availability::Local(path(2)));
    f.controller.fetch_finished(id(2), Ok(()));
    assert_eq!(f.player.plays(), [path(2)]);
    assert_eq!(f.controller.status(), QueueStatus::Playing);
}

#[test]
fn a_cloud_only_song_reached_without_prefetch_is_fetched_then() {
    let files = FakeFiles::default();
    files.set(1, Availability::CloudOnly);
    let mut f = Fixture::with(files, None);
    f.controller.play(songs(2), 0, album());
    assert_eq!(f.files.fetches(), [1]);
    assert_eq!(f.controller.status(), QueueStatus::Downloading);
}

#[test]
fn a_song_that_cant_be_fetched_is_skipped_with_a_notice() {
    let files = FakeFiles::default();
    files.set(2, Availability::CloudOnly);
    let mut f = Fixture::with(files, None);
    f.controller.play(songs(3), 0, album());
    f.end_song();
    f.player.calls();
    f.events();

    f.controller.fetch_finished(id(2), Err("offline".into()));

    assert_eq!(f.player.plays(), [path(3)]);
    let entry = f.controller.queue().entries()[1].id;
    assert!(f.events().contains(&QueueEvent::Skipped {
        entry,
        song: id(2),
        reason: SkipReason::Unfetchable {
            message: "offline".into()
        }
    }));
}

#[test]
fn a_song_known_to_be_unfetchable_is_skipped_at_once() {
    let files = FakeFiles::default();
    files.set(2, Availability::Unfetchable("offline".into()));
    let mut f = Fixture::with(files, None);
    f.controller.play(songs(3), 0, album());
    f.player.calls();
    f.end_song();
    assert_eq!(f.player.plays(), [path(3)]);
}

#[test]
fn the_playing_song_and_the_next_are_told_wherever_their_files_are() {
    let mut f = Fixture::new();
    assert_eq!(f.controller.playing_and_next(), []);
    f.controller.play(songs(3), 0, album());
    f.files.set(2, Availability::CloudOnly);
    assert_eq!(f.controller.playing_and_next(), [id(1), id(2)]);
    f.controller.jump_to(f.controller.queue().entries()[2].id);
    assert_eq!(f.controller.playing_and_next(), [id(3)]);
    f.controller.set_repeat(Repeat::All);
    assert_eq!(f.controller.playing_and_next(), [id(3), id(1)]);
    // The same Song again is only one.
    f.controller.set_repeat(Repeat::One);
    assert_eq!(f.controller.playing_and_next(), [id(3)]);
}

#[test]
fn the_next_song_comes_from_the_queue_and_repeat() {
    let mut f = Fixture::new();
    f.controller.play(songs(2), 0, album());
    let second = f.controller.queue().entries()[1].id;
    assert_eq!(f.controller.next_song(), Some((second, path(2))));
    f.controller.set_repeat(Repeat::One);
    let first = f.controller.queue().entries()[0].id;
    assert_eq!(f.controller.next_song(), Some((first, path(1))));
    f.files.set(1, Availability::CloudOnly);
    assert_eq!(f.controller.next_song(), None);
}

#[test]
fn adding_to_an_empty_queue_cues_without_playing() {
    let mut f = Fixture::new();
    f.controller.add_to_queue(vec![song(4, "x")]);
    assert!(f.player.plays().is_empty());
    assert_eq!(f.controller.status(), QueueStatus::Paused);
    f.controller.resume();
    assert_eq!(f.player.plays(), [path(4)]);
}

#[test]
fn removing_the_playing_song_plays_the_next_one() {
    let mut f = Fixture::new();
    f.controller.play(songs(3), 0, album());
    f.player.calls();
    let current = f.controller.queue().current().unwrap().id;
    f.controller.remove(current);
    assert_eq!(f.player.plays(), [path(2)]);
}

#[test]
fn restarting_the_app_restores_the_queue_paused_at_the_same_position() {
    let dir = tempfile::tempdir().unwrap();
    let store = QueueStore::at(dir.path().join("queue.json"));
    let entries = {
        let mut f = Fixture::with(FakeFiles::default(), Some(store.clone()));
        f.controller.play(songs(5), 2, album());
        f.controller.add_to_queue(vec![song(9, "x")]);
        f.controller.set_repeat(Repeat::All);
        f.controller.set_shuffle(true);
        f.player.set_position(83_250);
        f.controller.pause();
        // The app also saves on quit.
        f.controller.save().unwrap();
        f.controller.queue().clone()
    };

    let mut f = Fixture::with(FakeFiles::default(), Some(store));

    assert_eq!(f.controller.queue(), &entries);
    assert_eq!(f.controller.status(), QueueStatus::Paused);
    assert_eq!(f.controller.position_ms(), 83_250);
    assert_eq!(f.controller.queue().repeat(), Repeat::All);
    assert!(f.controller.queue().shuffle());
    // Nothing is loaded until the user resumes, then the same Song plays from there.
    assert!(f.player.calls().is_empty());
    f.controller.resume();
    assert_eq!(
        f.player.calls(),
        [
            Call::Play(path(3)),
            Call::Pause,
            Call::Seek(83_250),
            Call::Resume
        ]
    );
    assert_eq!(f.controller.status(), QueueStatus::Playing);
}

#[test]
fn every_change_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let store = QueueStore::at(dir.path().join("queue.json"));
    let mut f = Fixture::with(FakeFiles::default(), Some(store.clone()));
    f.controller.play(songs(3), 0, album());
    f.end_song();

    let saved = store.load().unwrap().unwrap();
    assert_eq!(n(saved.queue.current().unwrap().song), 2);
}

#[test]
fn a_damaged_saved_queue_starts_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("queue.json");
    std::fs::write(&path, "{ not json").unwrap();
    let f = Fixture::with(FakeFiles::default(), Some(QueueStore::at(path)));
    assert!(f.controller.queue().is_empty());
    assert_eq!(f.controller.status(), QueueStatus::Stopped);
}

#[test]
fn events_serialize_with_a_type_tag() {
    let event = QueueEvent::Skipped {
        entry: EntryId(uuid::Uuid::nil()),
        song: SongId(uuid::Uuid::nil()),
        reason: SkipReason::Missing,
    };
    assert_eq!(
        serde_json::to_value(&event).unwrap(),
        serde_json::json!({
            "type": "skipped",
            "entry": "00000000-0000-0000-0000-000000000000",
            "song": "00000000-0000-0000-0000-000000000000",
            "reason": { "type": "missing" }
        })
    );
}
