//! "Now playing": showing the playing Song on the user's Last.fm profile
//! (docs/spec/lastfm.md, "Now playing"). Off until the user turns it on.
//!
//! [`NowPlaying`] says when a Song is to be shown. Like
//! [`PlayTracker`](crate::plays::PlayTracker) it is plain data, fed the player's events
//! and then its status. [`show`] sends one, once: a failure is never tried again, since
//! by then it may no longer be true.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::api::Client;
use super::{LastfmSettings, Track, note_problem};
use crate::app_data::{AppData, AppDataError};
use crate::playback::{PlayState, PlayerEvent, PlayerStatus};
use crate::plays::Moment;

/// Resuming after a pause at least this long shows the Song again.
pub const LONG_PAUSE: Duration = Duration::from_secs(5 * 60);

/// Decides when the playing Song is to be shown (again).
#[derive(Debug, Default)]
pub struct NowPlaying {
    /// The Song the player has loaded.
    current: Option<PathBuf>,
    /// It is to be shown as soon as it is heard.
    due: bool,
    paused_since: Option<Moment>,
}

impl NowPlaying {
    /// Feeds an event of the player's. The [`NowPlaying::tick`] after it says what to show.
    pub fn on_event(&mut self, event: &PlayerEvent) {
        match event {
            // Repeat-one's next pass is either, with the same Song.
            PlayerEvent::Started { path } | PlayerEvent::Advanced { path, .. } => self.start(path),
            PlayerEvent::Ended { .. } | PlayerEvent::Failed { .. } => *self = Self::default(),
            PlayerEvent::OutputChanged { .. }
            | PlayerEvent::OutputLost { .. }
            | PlayerEvent::OutputFailed { .. } => {}
        }
    }

    /// Feeds the player's status, read after its events. Returns the Song to show now.
    pub fn tick(&mut self, status: &PlayerStatus, now: Moment) -> Option<PathBuf> {
        match (status.state, &status.path) {
            // The event that explains another Song is on its way.
            (_, path) if path.is_some() && *path != self.current => None,
            (PlayState::Playing, Some(path)) => {
                let paused = self.paused_since.take();
                self.due |= paused.is_some_and(|since| passed(since, now) >= LONG_PAUSE);
                std::mem::take(&mut self.due).then(|| path.clone())
            }
            (PlayState::Paused, Some(_)) => {
                self.paused_since.get_or_insert(now);
                None
            }
            _ => {
                *self = Self::default();
                None
            }
        }
    }

    fn start(&mut self, path: &Path) {
        *self = Self {
            current: Some(path.to_owned()),
            due: true,
            paused_since: None,
        };
    }
}

/// The monotonic clock may stand still while the computer sleeps, so the wall clock counts
/// too.
fn passed(since: Moment, now: Moment) -> Duration {
    let wall = u64::try_from(now.utc_ms - since.utc_ms).unwrap_or(0);
    now.instant
        .saturating_duration_since(since.instant)
        .max(Duration::from_millis(wall))
}

/// Whether the playing Song is to be shown right now: an account is connected and needs
/// nothing from the user, and both **Send plays** and the switch for this are on.
pub fn is_on(app: &AppData) -> bool {
    LastfmSettings::load(app)
        .inspect_err(|e| log::warn!("couldn't read Last.fm's settings: {e}"))
        .is_ok_and(|s| s.sending().is_some_and(|(_, c)| c.show_now_playing))
}

/// Shows a Song, if it [`is_on`]. Tried once, whatever Last.fm answers. A refused session
/// or key is remembered as for a Play.
pub fn show(app: &AppData, client: &Client, track: &Track) -> Result<(), AppDataError> {
    let settings = LastfmSettings::load(app)?;
    let Some((key, connection)) = settings.sending().filter(|(_, c)| c.show_now_playing) else {
        return Ok(());
    };
    let Err(e) = client.update_now_playing(key, &connection.session, track) else {
        return Ok(());
    };
    log::info!("couldn't show the playing Song on Last.fm: {e}");
    match e.problem() {
        Some(problem) => note_problem(app, key, connection, problem),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    struct Player {
        now_playing: NowPlaying,
        now: Moment,
        status: PlayerStatus,
        shown: Vec<PathBuf>,
    }

    impl Player {
        fn new() -> Self {
            Self {
                now_playing: NowPlaying::default(),
                now: Moment {
                    instant: Instant::now(),
                    utc_ms: 1_800_000_000_000,
                    tz_offset_min: 0,
                },
                status: PlayerStatus {
                    state: PlayState::Stopped,
                    path: None,
                    position_ms: 0,
                    duration_ms: Some(200_000),
                    volume: 1.0,
                    output_device: None,
                },
                shown: Vec::new(),
            }
        }

        fn event(&mut self, event: PlayerEvent) {
            self.now_playing.on_event(&event);
        }

        /// A few ticks in this state.
        fn stay(&mut self, state: PlayState) {
            self.status.state = state;
            for _ in 0..3 {
                self.now = self.now.after_ms(500);
                self.status.position_ms += 500;
                self.shown
                    .extend(self.now_playing.tick(&self.status, self.now));
            }
        }

        fn start(&mut self, path: &str) {
            self.event(PlayerEvent::Started { path: path.into() });
            self.status.path = Some(path.into());
            self.stay(PlayState::Playing);
        }

        fn shown(&mut self) -> Vec<String> {
            let shown = std::mem::take(&mut self.shown);
            shown.iter().map(|p| p.display().to_string()).collect()
        }
    }

    #[test]
    fn a_song_is_shown_when_it_starts_and_on_each_pass_of_repeat_one() {
        let mut p = Player::new();
        p.start("a");
        assert_eq!(p.shown(), ["a"]);
        // Gapless, to the next Song and then to itself.
        for (from, path) in [("a", "b"), ("b", "b")] {
            p.event(PlayerEvent::Advanced {
                from: from.into(),
                path: path.into(),
            });
            p.status.path = Some(path.into());
            p.stay(PlayState::Playing);
            assert_eq!(p.shown(), ["b"]);
        }
        // With a gap.
        p.event(PlayerEvent::Ended { path: "b".into() });
        p.start("b");
        assert_eq!(p.shown(), ["b"]);
    }

    #[test]
    fn a_seek_or_a_short_pause_shows_nothing_again_but_a_long_pause_does() {
        let mut p = Player::new();
        p.start("a");
        p.shown();
        for position in [150_000, 0] {
            p.status.position_ms = position;
            p.stay(PlayState::Playing);
        }
        p.stay(PlayState::Paused);
        p.now = p.now.after_ms(4 * 60 * 1000);
        p.stay(PlayState::Playing);
        assert!(p.shown().is_empty());

        p.stay(PlayState::Paused);
        p.now = p.now.after_ms(5 * 60 * 1000);
        p.stay(PlayState::Paused);
        assert!(p.shown().is_empty(), "not while paused");
        p.stay(PlayState::Playing);
        assert_eq!(p.shown(), ["a"]);

        // The computer slept: only the wall clock went on.
        p.stay(PlayState::Paused);
        p.now.utc_ms += 60 * 60 * 1000;
        p.stay(PlayState::Playing);
        assert_eq!(p.shown(), ["a"]);
    }

    #[test]
    fn a_song_loaded_paused_is_shown_once_it_is_heard_and_a_skipped_one_never() {
        let mut p = Player::new();
        p.event(PlayerEvent::Started { path: "a".into() });
        p.status.path = Some("a".into());
        p.stay(PlayState::Paused);
        assert!(p.shown().is_empty());
        p.stay(PlayState::Playing);
        assert_eq!(p.shown(), ["a"]);

        p.event(PlayerEvent::Started { path: "b".into() });
        p.event(PlayerEvent::Failed {
            path: "b".into(),
            message: "damaged".into(),
        });
        p.start("c");
        assert_eq!(p.shown(), ["c"]);
        p.stay(PlayState::Stopped);
        assert!(p.shown().is_empty());
    }
}
