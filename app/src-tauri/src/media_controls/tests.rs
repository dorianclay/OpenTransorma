use std::cell::RefCell;

use super::*;

fn song_id() -> SongId {
    SongId(uuid::Uuid::new_v4())
}

fn row(id: SongId) -> SongRow {
    SongRow {
        id,
        rel_path: "Artist/Album/01 Song.flac".into(),
        title: Some("Song".into()),
        artist: Some("Artist".into()),
        album: Some("Album".into()),
        duration_ms: Some(180_000),
        status: "present".into(),
        cloud_only: false,
        tags_state: "read".into(),
    }
}

fn track(id: SongId) -> Track {
    Track::new(&row(id), None)
}

fn cover(data: &[u8]) -> Arc<Cover> {
    Arc::new(Cover::new(Artwork {
        mime_type: Some("image/png".into()),
        data: data.to_vec(),
    }))
}

fn playing(track: &Track, secs: u64) -> Option<Now> {
    Some(Now {
        track: track.clone(),
        playback: Playback {
            state: State::Playing,
            position: Duration::from_secs(secs),
        },
    })
}

fn paused(track: &Track, secs: u64) -> Option<Now> {
    Some(Now {
        track: track.clone(),
        playback: Playback {
            state: State::Paused,
            position: Duration::from_secs(secs),
        },
    })
}

// ---- Song → what the OS shows ----

#[test]
fn a_track_has_the_songs_details() {
    let id = song_id();
    let t = Track::new(&row(id), Some(cover(b"art")));
    assert_eq!(t.song, id);
    assert_eq!(t.title, "Song");
    assert_eq!(t.artist.as_deref(), Some("Artist"));
    assert_eq!(t.album.as_deref(), Some("Album"));
    assert_eq!(t.duration, Some(Duration::from_secs(180)));
    assert_eq!(t.cover, Some(cover(b"art")));
}

#[test]
fn an_untitled_song_shows_its_file_name_and_blank_tags_show_nothing() {
    let mut r = row(song_id());
    r.title = None;
    r.artist = Some(String::new());
    r.album = None;
    r.duration_ms = None;
    let t = Track::new(&r, None);
    assert_eq!(t.title, "01 Song.flac");
    assert_eq!(t.artist, None);
    assert_eq!(t.album, None);
    assert_eq!(t.duration, None);
}

#[test]
fn covers_are_equal_when_their_bytes_are() {
    assert_eq!(cover(b"one"), cover(b"one"));
    assert_ne!(cover(b"one"), cover(b"two"));
}

// ---- The Queue → Now ----

#[test]
fn nothing_shows_until_something_has_played() {
    let t = track(song_id());
    let mut has_played = false;
    // A Queue reopened paused, or waiting for a download, doesn't take the OS controls.
    for status in [QueueStatus::Paused, QueueStatus::Downloading] {
        assert_eq!(
            now(Some(t.clone()), status, Duration::ZERO, &mut has_played),
            None
        );
    }
    assert_eq!(
        now(
            Some(t.clone()),
            QueueStatus::Playing,
            Duration::from_secs(3),
            &mut has_played
        ),
        playing(&t, 3)
    );
    // Once it has, pausing (or waiting for a download) shows paused.
    assert_eq!(
        now(
            Some(t.clone()),
            QueueStatus::Paused,
            Duration::from_secs(4),
            &mut has_played
        ),
        paused(&t, 4)
    );
    assert_eq!(
        now(
            Some(t.clone()),
            QueueStatus::Downloading,
            Duration::ZERO,
            &mut has_played
        ),
        paused(&t, 0)
    );
}

#[test]
fn stopped_or_an_empty_queue_shows_nothing() {
    let t = track(song_id());
    let mut has_played = true;
    assert_eq!(
        now(
            Some(t),
            QueueStatus::Stopped,
            Duration::ZERO,
            &mut has_played
        ),
        None
    );
    assert_eq!(
        now(None, QueueStatus::Playing, Duration::ZERO, &mut has_played),
        None
    );
}

// ---- What the OS is told ----

#[test]
fn a_new_song_sends_its_track_and_playback() {
    let mut p = Publisher::default();
    let at = Instant::now();
    let t = track(song_id());
    assert_eq!(
        p.update(playing(&t, 0), at),
        Some(Update::Show {
            track: Some(t.clone()),
            playback: Playback {
                state: State::Playing,
                position: Duration::ZERO
            }
        })
    );
    let next = track(song_id());
    assert_eq!(
        p.update(playing(&next, 0), at + Duration::from_secs(1)),
        Some(Update::Show {
            track: Some(next),
            playback: Playback {
                state: State::Playing,
                position: Duration::ZERO
            }
        })
    );
}

#[test]
fn playing_on_as_expected_sends_nothing() {
    let mut p = Publisher::default();
    let at = Instant::now();
    let t = track(song_id());
    p.update(playing(&t, 10), at);
    for s in 1..30 {
        assert_eq!(
            p.update(playing(&t, 10 + s), at + Duration::from_secs(s)),
            None
        );
    }
    // A little behind (the position is as heard) is still as expected.
    assert_eq!(
        p.update(playing(&t, 39), at + Duration::from_secs(30)),
        None
    );
}

#[test]
fn a_paused_song_stays_put() {
    let mut p = Publisher::default();
    let at = Instant::now();
    let t = track(song_id());
    p.update(paused(&t, 10), at);
    assert_eq!(p.update(paused(&t, 10), at + Duration::from_secs(60)), None);
}

#[test]
fn pausing_and_resuming_send_the_state_and_position() {
    let mut p = Publisher::default();
    let at = Instant::now();
    let t = track(song_id());
    p.update(playing(&t, 0), at);
    let pause = p.update(paused(&t, 5), at + Duration::from_secs(5));
    assert_eq!(
        pause,
        Some(Update::Show {
            track: None,
            playback: Playback {
                state: State::Paused,
                position: Duration::from_secs(5)
            }
        })
    );
    let resume = p.update(playing(&t, 5), at + Duration::from_secs(20));
    assert_eq!(
        resume,
        Some(Update::Show {
            track: None,
            playback: Playback {
                state: State::Playing,
                position: Duration::from_secs(5)
            }
        })
    );
}

#[test]
fn seeking_sends_the_new_position() {
    let mut p = Publisher::default();
    let at = Instant::now();
    let t = track(song_id());
    p.update(playing(&t, 0), at);
    assert_eq!(
        p.update(playing(&t, 90), at + Duration::from_secs(2)),
        Some(Update::Show {
            track: None,
            playback: Playback {
                state: State::Playing,
                position: Duration::from_secs(90)
            }
        })
    );
    // Seeking back while paused too.
    p.update(paused(&t, 91), at + Duration::from_secs(3));
    assert!(
        p.update(paused(&t, 30), at + Duration::from_secs(4))
            .is_some()
    );
}

#[test]
fn changed_details_or_artwork_send_the_track_again() {
    let mut p = Publisher::default();
    let at = Instant::now();
    let id = song_id();
    let t = track(id);
    p.update(playing(&t, 0), at);
    let mut retitled = t.clone();
    retitled.title = "New title".into();
    assert!(matches!(
        p.update(playing(&retitled, 1), at + Duration::from_secs(1)),
        Some(Update::Show { track: Some(_), .. })
    ));
    let mut with_art = retitled.clone();
    with_art.cover = Some(cover(b"art"));
    assert!(matches!(
        p.update(playing(&with_art, 2), at + Duration::from_secs(2)),
        Some(Update::Show { track: Some(_), .. })
    ));
    // The same artwork read again is no change.
    let mut same_art = with_art.clone();
    same_art.cover = Some(cover(b"art"));
    assert_eq!(
        p.update(playing(&same_art, 3), at + Duration::from_secs(3)),
        None
    );
}

#[test]
fn stopping_clears_once() {
    let mut p = Publisher::default();
    let at = Instant::now();
    assert_eq!(p.update(None, at), None);
    assert!(!p.showing());
    p.update(playing(&track(song_id()), 0), at);
    assert!(p.showing());
    assert_eq!(p.update(None, at), Some(Update::Clear));
    assert_eq!(p.update(None, at), None);
    assert!(!p.showing());
}

// ---- Commands from the OS → the app ----

#[derive(Default)]
struct FakeApp {
    status: Option<QueueStatus>,
    position: Duration,
    duration: Option<Duration>,
    calls: RefCell<Vec<String>>,
}

impl FakeApp {
    fn with(status: QueueStatus) -> Self {
        Self {
            status: Some(status),
            position: Duration::from_secs(30),
            duration: Some(Duration::from_secs(180)),
            ..Self::default()
        }
    }

    fn after(&self, command: Command) -> Vec<String> {
        handle(command, self);
        self.calls.take()
    }
}

impl Remote for FakeApp {
    fn status(&self) -> Option<QueueStatus> {
        self.status
    }
    fn position(&self) -> Duration {
        self.position
    }
    fn duration(&self) -> Option<Duration> {
        self.duration
    }
    fn resume(&self) {
        self.calls.borrow_mut().push("resume".into());
    }
    fn pause(&self) {
        self.calls.borrow_mut().push("pause".into());
    }
    fn next(&self) {
        self.calls.borrow_mut().push("next".into());
    }
    fn previous(&self) {
        self.calls.borrow_mut().push("previous".into());
    }
    fn seek(&self, to: Duration) {
        self.calls
            .borrow_mut()
            .push(format!("seek {}", to.as_secs()));
    }
    fn raise(&self) {
        self.calls.borrow_mut().push("raise".into());
    }
    fn quit(&self) {
        self.calls.borrow_mut().push("quit".into());
    }
}

#[test]
fn commands_take_the_apps_own_paths() {
    let app = FakeApp::with(QueueStatus::Playing);
    assert_eq!(app.after(Command::Play), ["resume"]);
    assert_eq!(app.after(Command::Pause), ["pause"]);
    assert_eq!(app.after(Command::Stop), ["pause"]);
    assert_eq!(app.after(Command::Next), ["next"]);
    assert_eq!(app.after(Command::Previous), ["previous"]);
    assert_eq!(app.after(Command::Raise), ["raise"]);
    assert_eq!(app.after(Command::Quit), ["quit"]);
}

#[test]
fn toggle_pauses_what_plays_and_plays_the_rest() {
    for (status, call) in [
        (QueueStatus::Playing, "pause"),
        (QueueStatus::Downloading, "pause"),
        (QueueStatus::Paused, "resume"),
        (QueueStatus::Stopped, "resume"),
    ] {
        assert_eq!(FakeApp::with(status).after(Command::Toggle), [call]);
    }
    assert!(FakeApp::default().after(Command::Toggle).is_empty());
}

#[test]
fn seeking_stays_within_the_song() {
    let app = FakeApp::with(QueueStatus::Playing);
    assert_eq!(
        app.after(Command::SeekTo(Duration::from_secs(60))),
        ["seek 60"]
    );
    assert_eq!(
        app.after(Command::SeekTo(Duration::from_secs(999))),
        ["seek 180"]
    );
    let by = |forward, secs| Command::SeekBy {
        forward,
        by: Duration::from_secs(secs),
    };
    assert_eq!(app.after(by(true, 10)), ["seek 40"]);
    assert_eq!(app.after(by(false, 10)), ["seek 20"]);
    assert_eq!(app.after(by(false, 60)), ["seek 0"]);
    assert_eq!(app.after(by(true, 600)), ["seek 180"]);
}
