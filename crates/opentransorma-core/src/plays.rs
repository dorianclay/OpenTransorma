//! What counts as a Play (docs/spec/queue-and-playback.md, "What counts as a Play").
//!
//! A Play is recorded when the Song is **longer than 30 s** and the user has **actually
//! listened** to at least half of it or 4 minutes, whichever comes first.
//!
//! [`PlayTracker`] applies that rule to what the [`Player`](crate::playback::Player)
//! reports. It is plain data, starts no threads and reads no clock itself: its owner
//! feeds it the player's events and, every few hundred milliseconds while a Song is
//! loaded, the player's status, each with the [`Moment`] it happened. When a listening
//! of a Song ends (the Song ended, the player moved on, stopped or failed, or the app
//! calls [`PlayTracker::finish`]) and it counts, the tracker returns a [`HeardPlay`];
//! [`Library::record_play`](crate::library::Library::record_play) then writes it to the
//! Listening History.
//!
//! ```text
//! loop {
//!     for event in events.try_iter() {            // drain events first,
//!         queue.handle_player_event(&event);
//!         if let Some(heard) = tracker.on_event(&event, Moment::now()) {
//!             library.record_play(&app, &heard)?;
//!         }
//!     }
//!     let status = player.status();               // then read the status
//!     if let Some(heard) = tracker.tick(&status, Moment::now()) {
//!         library.record_play(&app, &heard)?;
//!     }
//!     sleep(PlayTracker::TICK_INTERVAL);
//! }
//! // On quit or closing the Library: tracker.finish(Moment::now()), and record it.
//! ```
//!
//! # How listening time is counted
//!
//! - **Heard time, not position:** between two ticks, the position's advance counts
//!   only if it is no more than the wall-clock time that passed (plus a little slack
//!   for timer jitter). A bigger jump is a seek forward and counts nothing.
//!   The tick interval in which a seek happens counts nothing either way.
//! - **Seeking back:** re-listening counts again. "Actually listened" is time spent
//!   listening, the way Last.fm counts it, so playing the second half twice counts
//!   both times.
//! - **Pausing:** a paused Song's position doesn't move, so nothing is counted; pausing
//!   and resuming is still one Play.
//! - **Repeat-one:** each pass is its own listening, whether the player replays the Song
//!   with `Ended` + `Started` or gaplessly with `Advanced { from: a, path: a }`.
//! - **Gapless changes of Song:** `Advanced` means `from` played to its end, so the time
//!   from the last tick to its end is counted for it, and a new listening of `path`
//!   starts at zero.
//! - **Unknown length:** if the player never reports the Song's length, only the
//!   4-minute rule can apply.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::playback::{PlayState, PlayerEvent, PlayerStatus};

/// Songs this long or shorter never count as a Play.
pub const MIN_SONG_MS: u64 = 30_000;

/// Listening this long always counts, even if it is less than half the Song.
pub const ENOUGH_MS: u64 = 240_000;

/// How much more the position may advance than the clock between two ticks before it is
/// taken as a seek forward.
const SEEK_SLACK_MS: u64 = 1_000;

/// Whether `heard_ms` of listening to a Song of `duration_ms` counts as a Play.
pub fn counts_as_play(duration_ms: Option<u64>, heard_ms: u64) -> bool {
    match duration_ms {
        Some(duration) => {
            duration > MIN_SONG_MS && (heard_ms >= ENOUGH_MS || heard_ms * 2 >= duration)
        }
        // Without a length, only the 4-minute rule can be applied (such a Song is
        // necessarily longer than 30 s).
        None => heard_ms >= ENOUGH_MS,
    }
}

/// A point in time, on both clocks the tracker needs: the monotonic one to measure
/// listening, and the wall clock (with the local time zone) to say when a Play started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    pub instant: Instant,
    /// Unix milliseconds, UTC.
    pub utc_ms: i64,
    /// The local time zone's offset from UTC, in minutes (UTC+2 is `120`).
    pub tz_offset_min: i32,
}

impl Moment {
    /// Now, in this device's time zone.
    pub fn now() -> Self {
        let local = chrono::Local::now();
        Self {
            instant: Instant::now(),
            utc_ms: local.timestamp_millis(),
            tz_offset_min: local.offset().local_minus_utc() / 60,
        }
    }

    /// This moment plus `ms` milliseconds, on both clocks.
    pub fn after_ms(self, ms: u64) -> Self {
        Self {
            instant: self.instant + Duration::from_millis(ms),
            utc_ms: self.utc_ms + ms as i64,
            tz_offset_min: self.tz_offset_min,
        }
    }
}

/// A listening of a Song that counts as a Play, ready for
/// [`Library::record_play`](crate::library::Library::record_play).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeardPlay {
    /// The Song's file, as the player had it.
    pub path: PathBuf,
    /// When the listening started: Unix milliseconds, UTC.
    pub started_at: i64,
    pub tz_offset_min: i32,
    /// How long the user actually listened.
    pub played_ms: u64,
    /// The Song's length as the player reported it.
    pub duration_ms: Option<u64>,
}

/// One listening of one Song, in progress.
#[derive(Debug, Clone)]
struct Listening {
    path: PathBuf,
    started_at: i64,
    tz_offset_min: i32,
    heard_ms: u64,
    duration_ms: Option<u64>,
    /// The position and time of the last tick (or of the start).
    last_position_ms: u64,
    last_at: Instant,
}

impl Listening {
    fn start(path: &Path, position_ms: u64, now: Moment) -> Self {
        Self {
            path: path.to_owned(),
            started_at: now.utc_ms,
            tz_offset_min: now.tz_offset_min,
            heard_ms: 0,
            duration_ms: None,
            last_position_ms: position_ms,
            last_at: now.instant,
        }
    }

    /// Counts the advance to `position_ms` at `now` if it was heard.
    fn advance(&mut self, position_ms: u64, now: Instant) {
        if position_ms >= self.last_position_ms {
            let moved = position_ms - self.last_position_ms;
            let elapsed = now.saturating_duration_since(self.last_at).as_millis() as u64;
            if moved <= elapsed + SEEK_SLACK_MS {
                self.heard_ms += moved;
            }
        }
        // Moving back (a seek back) counts nothing, and listening carries on from there.
        self.last_position_ms = position_ms;
        self.last_at = now;
    }

    /// The Song played to its end at `now`.
    fn played_to_end(&mut self, now: Instant) {
        if let Some(duration) = self.duration_ms {
            self.advance(duration.max(self.last_position_ms), now);
        }
    }

    fn into_play(self) -> Option<HeardPlay> {
        counts_as_play(self.duration_ms, self.heard_ms).then_some(HeardPlay {
            path: self.path,
            started_at: self.started_at,
            tz_offset_min: self.tz_offset_min,
            played_ms: self.heard_ms,
            duration_ms: self.duration_ms,
        })
    }
}

/// Applies the counting rule to the player's events and status. See the module docs
/// for how to drive it.
#[derive(Debug, Default)]
pub struct PlayTracker {
    current: Option<Listening>,
}

impl PlayTracker {
    /// How often to call [`PlayTracker::tick`] while a Song is loaded. Less often only
    /// makes seeks less precisely told apart from listening.
    pub const TICK_INTERVAL: Duration = Duration::from_millis(500);

    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds an event from the player. Returns the listening that just ended, if it
    /// counts as a Play.
    pub fn on_event(&mut self, event: &PlayerEvent, now: Moment) -> Option<HeardPlay> {
        match event {
            PlayerEvent::Started { path } => {
                let ended = self.end();
                self.current = Some(Listening::start(path, 0, now));
                ended
            }
            PlayerEvent::Advanced { from, path } => {
                let ended = match &mut self.current {
                    Some(l) if l.path == *from => {
                        l.played_to_end(now.instant);
                        self.end()
                    }
                    // Already following `path` (a tick saw it first).
                    Some(l) if l.path == *path => return None,
                    _ => self.end(),
                };
                self.current = Some(Listening::start(path, 0, now));
                ended
            }
            PlayerEvent::Ended { path } => match &mut self.current {
                Some(l) if l.path == *path => {
                    l.played_to_end(now.instant);
                    self.end()
                }
                _ => None,
            },
            PlayerEvent::Failed { path, .. } => match &self.current {
                Some(l) if l.path == *path => self.end(),
                _ => None,
            },
            PlayerEvent::OutputChanged { .. }
            | PlayerEvent::OutputLost { .. }
            | PlayerEvent::OutputFailed { .. } => None,
        }
    }

    /// Feeds the player's status, read after draining its events. Returns the listening
    /// that just ended (because the player stopped), if it counts as a Play.
    ///
    /// A status for a Song other than the one being followed is ignored: the event that
    /// explains the change is on its way.
    pub fn tick(&mut self, status: &PlayerStatus, now: Moment) -> Option<HeardPlay> {
        let path = match (status.state, &status.path) {
            (PlayState::Playing | PlayState::Paused, Some(path)) => path,
            _ => return self.end(),
        };
        let listening = self
            .current
            .get_or_insert_with(|| Listening::start(path, status.position_ms, now));
        if listening.path != *path {
            return None;
        }
        if status.duration_ms.is_some() {
            listening.duration_ms = status.duration_ms;
        }
        listening.advance(status.position_ms, now.instant);
        None
    }

    /// Ends the current listening without waiting for the player: call it when the app
    /// quits or closes the Library. Returns it if it counts as a Play.
    pub fn finish(&mut self, _now: Moment) -> Option<HeardPlay> {
        self.end()
    }

    /// The Song being listened to and how much of it has been heard so far.
    pub fn heard(&self) -> Option<(&Path, u64)> {
        self.current
            .as_ref()
            .map(|l| (l.path.as_path(), l.heard_ms))
    }

    fn end(&mut self) -> Option<HeardPlay> {
        self.current.take().and_then(Listening::into_play)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drives a tracker the way the app does, with a fake clock.
    struct Drive {
        tracker: PlayTracker,
        now: Moment,
        path: Option<PathBuf>,
        position_ms: u64,
        duration_ms: u64,
        state: PlayState,
        plays: Vec<HeardPlay>,
    }

    const TICK_MS: u64 = 500;

    impl Drive {
        fn new() -> Self {
            Self {
                tracker: PlayTracker::new(),
                now: Moment {
                    instant: Instant::now(),
                    utc_ms: 1_800_000_000_000,
                    tz_offset_min: 60,
                },
                path: None,
                position_ms: 0,
                duration_ms: 0,
                state: PlayState::Stopped,
                plays: Vec::new(),
            }
        }

        fn event(&mut self, event: PlayerEvent) {
            self.plays.extend(self.tracker.on_event(&event, self.now));
        }

        fn tick(&mut self) {
            let status = PlayerStatus {
                state: self.state,
                path: self.path.clone(),
                position_ms: self.position_ms,
                duration_ms: (self.duration_ms > 0).then_some(self.duration_ms),
                volume: 1.0,
                output_device: None,
            };
            self.plays.extend(self.tracker.tick(&status, self.now));
        }

        fn start(&mut self, path: &str, duration_ms: u64) {
            self.path = Some(path.into());
            self.position_ms = 0;
            self.duration_ms = duration_ms;
            self.state = PlayState::Playing;
            self.event(PlayerEvent::Started { path: path.into() });
            self.tick();
        }

        /// Plays on for `ms`, ticking along the way.
        fn listen(&mut self, ms: u64) {
            let mut left = ms;
            while left > 0 {
                let step = left.min(TICK_MS);
                self.now = self.now.after_ms(step);
                if self.state == PlayState::Playing {
                    self.position_ms += step;
                }
                left -= step;
                self.tick();
            }
        }

        fn seek(&mut self, to_ms: u64) {
            self.position_ms = to_ms;
        }

        fn stop(&mut self) {
            self.state = PlayState::Stopped;
            self.path = None;
            self.position_ms = 0;
            self.tick();
        }

        /// The current Song plays to its end and the player stops.
        fn end(&mut self) {
            let path = self.path.clone().unwrap();
            let left = self.duration_ms - self.position_ms;
            // The last stretch is heard but no tick sees it.
            self.now = self.now.after_ms(left);
            self.state = PlayState::Stopped;
            self.event(PlayerEvent::Ended { path });
            self.stop();
        }
    }

    #[test]
    fn the_rule() {
        assert!(!counts_as_play(Some(30_000), 30_000));
        assert!(counts_as_play(Some(30_001), 15_001));
        assert!(!counts_as_play(Some(300_000), 149_999));
        assert!(counts_as_play(Some(300_000), 150_000));
        assert!(counts_as_play(Some(600_000), 240_000));
        assert!(!counts_as_play(None, 239_999));
        assert!(counts_as_play(None, 240_000));
    }

    #[test]
    fn a_song_of_29_seconds_never_counts() {
        let mut d = Drive::new();
        d.start("/m/short.flac", 29_000);
        d.listen(29_000);
        d.end();
        assert!(d.plays.is_empty());
    }

    #[test]
    fn a_song_played_through_counts_once_with_what_was_heard() {
        let mut d = Drive::new();
        d.start("/m/a.flac", 60_000);
        d.listen(59_700);
        d.end();
        assert_eq!(
            d.plays,
            [HeardPlay {
                path: "/m/a.flac".into(),
                started_at: 1_800_000_000_000,
                tz_offset_min: 60,
                played_ms: 60_000,
                duration_ms: Some(60_000),
            }]
        );
    }

    #[test]
    fn half_the_song_is_enough_and_less_is_not() {
        let mut d = Drive::new();
        d.start("/m/a.flac", 200_000);
        d.listen(99_500);
        d.stop();
        assert!(d.plays.is_empty());

        d.start("/m/a.flac", 200_000);
        d.listen(100_000);
        d.stop();
        assert_eq!(d.plays.len(), 1);
        assert_eq!(d.plays[0].played_ms, 100_000);
    }

    #[test]
    fn a_ten_minute_song_counts_at_four_minutes() {
        let mut d = Drive::new();
        d.start("/m/long.flac", 600_000);
        d.listen(239_500);
        d.stop();
        assert!(d.plays.is_empty());

        d.start("/m/long.flac", 600_000);
        d.listen(240_000);
        d.stop();
        assert_eq!(d.plays.len(), 1);
    }

    #[test]
    fn seeking_forward_past_half_does_not_count() {
        let mut d = Drive::new();
        d.start("/m/a.flac", 300_000);
        d.listen(10_000);
        d.seek(200_000);
        d.listen(30_000);
        d.end();
        assert!(
            d.plays.is_empty(),
            "heard about 2 minutes of 5: {:?}",
            d.plays
        );
    }

    #[test]
    fn seeking_back_and_listening_again_counts_again() {
        let mut d = Drive::new();
        d.start("/m/a.flac", 300_000);
        d.listen(100_000);
        d.seek(0);
        d.listen(60_000);
        d.stop();
        assert_eq!(d.plays.len(), 1);
        // The tick interval in which the seek happened isn't counted.
        assert_eq!(d.plays[0].played_ms, 160_000 - TICK_MS);
    }

    #[test]
    fn pausing_counts_nothing_and_stays_one_play() {
        let mut d = Drive::new();
        d.start("/m/a.flac", 200_000);
        d.listen(60_000);
        d.state = PlayState::Paused;
        d.listen(3_600_000);
        d.state = PlayState::Playing;
        d.listen(40_000);
        d.stop();
        assert_eq!(d.plays.len(), 1);
        assert_eq!(d.plays[0].played_ms, 100_000);
    }

    #[test]
    fn repeat_one_twice_is_two_plays() {
        let mut d = Drive::new();
        d.start("/m/a.flac", 60_000);
        d.listen(59_800);
        // The player replays it gaplessly.
        d.now = d.now.after_ms(200);
        d.position_ms = 0;
        d.event(PlayerEvent::Advanced {
            from: "/m/a.flac".into(),
            path: "/m/a.flac".into(),
        });
        d.listen(59_800);
        // Then the queue replays it with play().
        d.end();
        d.start("/m/a.flac", 60_000);
        d.listen(10_000);
        d.stop();

        assert_eq!(d.plays.len(), 2);
        assert_eq!(d.plays[0].played_ms, 60_000);
        assert_eq!(d.plays[1].played_ms, 60_000);
        assert_eq!(d.plays[1].started_at, d.plays[0].started_at + 60_000);
    }

    #[test]
    fn a_gapless_advance_counts_the_first_song() {
        let mut d = Drive::new();
        d.start("/m/a.flac", 45_000);
        d.listen(44_600);
        // The next Song carries straight on; the status may show it before the event
        // arrives.
        d.now = d.now.after_ms(400);
        d.path = Some("/m/b.flac".into());
        d.position_ms = 0;
        d.duration_ms = 100_000;
        d.tick();
        assert!(d.plays.is_empty());
        d.event(PlayerEvent::Advanced {
            from: "/m/a.flac".into(),
            path: "/m/b.flac".into(),
        });
        assert_eq!(d.plays.len(), 1);
        assert_eq!(d.plays[0].path, PathBuf::from("/m/a.flac"));
        assert_eq!(d.plays[0].played_ms, 45_000);

        // The second Song is followed from zero.
        d.listen(30_000);
        assert_eq!(d.tracker.heard(), Some((Path::new("/m/b.flac"), 30_000)));
        d.stop();
        assert_eq!(d.plays.len(), 1, "30 s of 100 s is not a Play");
    }

    #[test]
    fn a_failed_song_counts_if_enough_was_heard() {
        let mut d = Drive::new();
        d.start("/m/a.flac", 100_000);
        d.listen(60_000);
        d.event(PlayerEvent::Failed {
            path: "/m/a.flac".into(),
            message: "damaged".into(),
        });
        assert_eq!(d.plays.len(), 1);
    }

    #[test]
    fn finishing_ends_the_current_listening() {
        let mut d = Drive::new();
        d.start("/m/a.flac", 100_000);
        d.listen(60_000);
        let heard = d.tracker.finish(d.now).unwrap();
        assert_eq!(heard.played_ms, 60_000);
        assert!(d.tracker.heard().is_none());
    }

    #[test]
    fn an_unknown_length_counts_only_at_four_minutes() {
        let mut d = Drive::new();
        d.start("/m/a.flac", 0);
        d.listen(200_000);
        d.stop();
        assert!(d.plays.is_empty());
        d.start("/m/a.flac", 0);
        d.listen(240_000);
        d.stop();
        assert_eq!(d.plays.len(), 1);
        assert_eq!(d.plays[0].duration_ms, None);
    }

    #[test]
    fn a_tracker_started_mid_song_counts_from_there() {
        let mut d = Drive::new();
        d.path = Some("/m/a.flac".into());
        d.duration_ms = 100_000;
        d.position_ms = 20_000;
        d.state = PlayState::Playing;
        d.tick();
        d.listen(50_000);
        d.stop();
        assert_eq!(d.plays.len(), 1);
        assert_eq!(d.plays[0].played_ms, 50_000);
    }
}
