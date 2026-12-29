//! The worker and connecting, against a pretend Last.fm on this machine. Nothing here
//! contacts the real one or opens a browser.

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use opentransorma_core::lastfm::api::ADDRESS;
use opentransorma_core::plays::HeardPlay;
use opentransorma_core::tags::write::{FieldEdit, TagEdit, write_tags};

use super::*;
use crate::session::{self, Activity, LibraryHandle, LibraryStatus, SessionEvent, SharedPlays};

#[path = "../../../../crates/opentransorma-core/tests/fake_lastfm/mod.rs"]
mod fake;
use fake::{ACCOUNT, FakeLastfm, KEY, Reply, SECRET, SESSION, TOKEN, error, working};

const QUICK: Timing = Timing {
    ask_every: Duration::from_millis(20),
    ask_at_most_every: Duration::from_millis(40),
    give_up_after: Duration::from_secs(60),
};
const WAIT: Duration = Duration::from_secs(30);

struct App {
    dir: tempfile::TempDir,
    data: AppData,
    fake: FakeLastfm,
    lastfm: Arc<Lastfm>,
    /// Every view announced, as the UI gets it.
    announced: Arc<Mutex<Vec<String>>>,
    /// The addresses opened in the "browser".
    opened: Arc<Mutex<Vec<String>>>,
}

fn app(reply: impl Fn(&fake::Request) -> Reply + Send + Sync + 'static) -> App {
    app_with(reply, QUICK)
}

fn app_with(
    reply: impl Fn(&fake::Request) -> Reply + Send + Sync + 'static,
    timing: Timing,
) -> App {
    let dir = tempfile::tempdir().unwrap();
    let data = AppData::at(dir.path().join("app-data"));
    let fake = FakeLastfm::start(reply);
    assert_ne!(fake.address, ADDRESS);
    let (announced, opened) = (Arc::<Mutex<Vec<String>>>::default(), Arc::default());
    let (tell, open) = (Arc::clone(&announced), Arc::clone(&opened));
    let lastfm = Lastfm::start(
        data.clone(),
        client(&fake),
        Box::new(move |page| {
            let opened: &Mutex<Vec<String>> = &open;
            opened.lock().unwrap().push(page.address());
            Ok(())
        }),
        Box::new(move |view| {
            tell.lock()
                .unwrap()
                .push(serde_json::to_string(view).unwrap());
        }),
        timing,
    )
    .unwrap();
    App {
        dir,
        data,
        fake,
        lastfm,
        announced,
        opened,
    }
}

fn client(fake: &FakeLastfm) -> Client {
    let http = Arc::new(UreqHttp::without_proxy());
    Client::at(http, &fake.address, Duration::ZERO)
}

fn key() -> Option<ApiKey> {
    ApiKey::new(KEY, SECRET)
}

impl App {
    fn view(&self) -> View {
        self.lastfm.view().unwrap()
    }

    fn wait_for(&self, what: &str, want: impl Fn(&View) -> bool) -> View {
        let deadline = Instant::now() + WAIT;
        loop {
            let view = self.view();
            if want(&view) {
                return view;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}: {view:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn connect(&self) {
        self.lastfm.connect(key()).unwrap();
        self.wait_for("the account", |v| {
            v.status.account.is_some() && v.status.problem.is_none()
        });
    }

    fn announced(&self) -> Vec<serde_json::Value> {
        let announced = self.announced.lock().unwrap();
        announced
            .iter()
            .map(|v| serde_json::from_str(v).unwrap())
            .collect()
    }

    /// Opens a Library with one tagged Song, telling Last.fm of Plays as the app does.
    fn library(&self) -> (LibraryHandle, PathBuf) {
        let root = self.dir.path().join("Music");
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let song = root.join("song.flac");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/opentransorma-core/tests/fixtures/audio/tone.flac");
        std::fs::copy(fixture, &song).unwrap();
        let edit = TagEdit {
            fields: vec![
                FieldEdit::set("TITLE", &["Guess"]),
                FieldEdit::set("ARTIST", &["Charli xcx, Billie Eilish"]),
            ],
            cover: None,
        };
        write_tags(&song, &edit).unwrap();

        let (tx, events) = mpsc::channel();
        let library = session::start(self.data.clone(), tx, SharedPlays::default());
        let lastfm = Arc::clone(&self.lastfm);
        std::thread::spawn(move || {
            for event in events {
                if event == SessionEvent::PlayToSend {
                    lastfm.wake();
                }
            }
        });
        library.open_folder(root).unwrap();
        let deadline = Instant::now() + WAIT;
        while !matches!(
            library.status(),
            LibraryStatus::Open {
                activity: Activity::Idle,
                ..
            }
        ) {
            assert!(Instant::now() < deadline, "{:?}", library.status());
            std::thread::sleep(Duration::from_millis(5));
        }
        (library, song)
    }

    /// Plays the Song now, as `count_plays` records it.
    fn play(&self, library: &LibraryHandle, song: &Path) {
        let heard = HeardPlay {
            path: song.to_owned(),
            started_at: now_ms(),
            tz_offset_min: 0,
            played_ms: 200_000,
            duration_ms: Some(200_000),
        };
        let to = lastfm::destination(&self.data, &heard);
        library.call(move |s| s.record_play(&heard, to)).unwrap();
    }
}

// ---- Connecting ------------------------------------------------------------------------

#[test]
fn connecting_opens_the_browser_and_notices_when_access_is_allowed() {
    let app = app(|r| match r.method() {
        "auth.getSession" => error(403, 14),
        _ => working(r),
    });
    assert!(!app.view().status.has_key);

    app.lastfm.connect(key()).unwrap();

    assert_eq!(app.view().connecting, Some(ConnectingView::Allowing));
    assert_eq!(
        *app.opened.lock().unwrap(),
        [format!(
            "https://www.last.fm/api/auth/?api_key={KEY}&token={TOKEN}"
        )]
    );
    // It keeps asking until the user allows access.
    app.fake.wait_for("auth.getSession", |seen| seen.len() >= 3);
    assert_eq!(app.view().status.account, None);
    app.fake.answer(working);
    let view = app.wait_for("the account", |v| v.status.account.is_some());
    assert_eq!(view.status.account.as_deref(), Some(ACCOUNT));
    assert!(view.status.send_plays && !view.status.show_now_playing);
    assert_eq!((view.connecting, view.connect_error), (None, None));

    // The UI heard of each step.
    app.wait_for("quiet", |_| {
        app.announced()
            .last()
            .is_some_and(|v| v["account"] == ACCOUNT && v["connecting"].is_null())
    });
    let stages: Vec<_> = app
        .announced()
        .iter()
        .map(|v| v["connecting"]["stage"].clone())
        .collect();
    assert!(stages.contains(&"checking".into()) && stages.contains(&"allowing".into()));
    assert!(app.lastfm.connect(None).is_err(), "already connected");
}

#[test]
fn cancelling_stops_asking_and_leaves_only_the_key() {
    let app = app(|r| match r.method() {
        "auth.getSession" => error(403, 14),
        _ => working(r),
    });
    app.lastfm.connect(key()).unwrap();
    app.fake
        .wait_for("auth.getSession", |seen| !seen.is_empty());
    app.lastfm.cancel();
    // Allowed just too late: nobody asks any more.
    app.fake.answer(working);
    std::thread::sleep(Duration::from_millis(200));
    let asked = app.fake.seen_of("auth.getSession").len();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(app.fake.seen_of("auth.getSession").len(), asked);
    let view = app.view();
    assert_eq!((view.connecting, view.connect_error), (None, None));
    let expected = Status {
        has_key: true,
        ..Status::default()
    };
    assert_eq!(view.status, expected);

    // With the key saved, connecting again needs nothing typed.
    app.lastfm.connect(None).unwrap();
    app.wait_for("the account", |v| v.status.account.is_some());
}

#[test]
fn a_request_that_runs_out_is_said_so() {
    // Ours first, then Last.fm's own answer that the token expired.
    let ours = Timing {
        give_up_after: Duration::from_millis(100),
        ..QUICK
    };
    for (timing, code) in [(ours, 14), (QUICK, 15)] {
        let app = app_with(
            move |r| match r.method() {
                "auth.getSession" => error(403, code),
                _ => working(r),
            },
            timing,
        );
        app.lastfm.connect(key()).unwrap();
        let view = app.wait_for("giving up", |v| v.connect_error.is_some());
        assert_eq!(view.connect_error.as_deref(), Some(RAN_OUT));
        assert_eq!(view.connecting, None);
        assert_eq!(view.status.account, None);
    }
}

#[test]
fn a_wrong_key_or_secret_is_said_there_and_then() {
    for (code, says) in [
        (10, "doesn't know this API key"),
        (13, "refused the shared secret"),
        (26, "suspended"),
        (11, "can't be reached"),
    ] {
        let app = app(move |_| error(403, code));
        app.lastfm.connect(key()).unwrap();
        let view = app.view();
        assert!(view.connect_error.unwrap().contains(says), "{code}");
        assert_eq!(view.connecting, None);
        assert!(!view.status.has_key, "not saved");
        assert!(app.opened.lock().unwrap().is_empty());
    }
    // Found out only once the session is asked for.
    let app = app(|r| match r.method() {
        "auth.getSession" => error(403, 13),
        _ => working(r),
    });
    app.lastfm.connect(key()).unwrap();
    let view = app.wait_for("the refusal", |v| v.connect_error.is_some());
    assert!(view.connect_error.unwrap().contains("shared secret"));
}

#[test]
fn asking_goes_on_while_last_fm_cannot_be_reached() {
    let app = app(|r| match r.method() {
        "auth.getSession" => Reply::Drop,
        _ => working(r),
    });
    app.lastfm.connect(key()).unwrap();
    app.fake.wait_for("auth.getSession", |seen| seen.len() >= 3);
    assert_eq!(app.view().connecting, Some(ConnectingView::Allowing));
    app.fake.answer(working);
    app.wait_for("the account", |v| v.status.account.is_some());
}

// ---- Sending ---------------------------------------------------------------------------

#[test]
fn a_play_made_while_connected_is_sent_and_one_made_while_sending_is_off_never_is() {
    let app = app(working);
    let (library, song) = app.library();
    app.play(&library, &song);
    app.connect();
    app.play(&library, &song);
    let sent = app.fake.wait_for("track.scrobble", |seen| !seen.is_empty());
    assert_eq!(sent[0].titles(), ["Guess"], "not the one from before");
    assert_eq!(sent[0].get("artist[0]"), "Charli xcx");
    assert_eq!(sent[0].get("sk"), SESSION);
    let view = app.wait_for("the time it was sent", |v| v.status.last_sent_at.is_some());
    assert_eq!(view.status.waiting, 0);

    app.lastfm.set_send_plays(false).unwrap();
    app.play(&library, &song);
    app.lastfm.set_send_plays(true).unwrap();
    app.play(&library, &song);
    app.fake.wait_for("track.scrobble", |seen| seen.len() >= 2);
    app.wait_for("nothing waiting", |v| v.status.waiting == 0);
    let sent = app.fake.seen_of("track.scrobble");
    assert_eq!(sent.iter().map(|r| r.titles().len()).sum::<usize>(), 2);
    let history = library
        .with_library(|l| Ok(l.listening_history(10)?))
        .unwrap();
    assert_eq!(history.len(), 4, "every one is in Listening History");
}

#[test]
fn an_answer_that_never_comes_delays_neither_the_library_nor_quitting() {
    let app = app(working);
    let (library, song) = app.library();
    app.connect();
    app.fake.answer(|_| Reply::Hang(Duration::from_secs(60)));
    app.play(&library, &song);
    app.fake.wait_for("track.scrobble", |seen| !seen.is_empty());

    let started = Instant::now();
    app.play(&library, &song);
    assert_eq!(app.view().status.waiting, 2);
    library.shutdown();
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "took {:?}",
        started.elapsed()
    );
    // Still waiting for the next start of the app.
    assert_eq!(app.view().status.waiting, 2);
}

#[test]
fn a_refused_sign_in_shows_until_it_is_fixed_and_being_offline_never_does() {
    let app = app(working);
    let (library, song) = app.library();
    app.connect();
    app.fake.answer(|_| Reply::Drop);
    app.play(&library, &song);
    let view = app.wait_for("trying again later", |v| v.retrying);
    assert_eq!((view.status.waiting, view.status.problem), (1, None));

    app.fake.answer(|_| error(403, 9));
    app.lastfm.retry_now();
    let view = app.wait_for("the refusal", |v| v.status.problem.is_some());
    assert_eq!(view.status.problem, Some(Problem::SignIn));
    assert!(!view.retrying);
    // Also for the next start of the app, before anything is sent.
    let again = lastfm::status(&app.data, now_ms()).unwrap();
    assert_eq!(again.problem, Some(Problem::SignIn));

    app.fake.answer(working);
    app.connect();
    let view = app.wait_for("the waiting Play", |v| v.status.waiting == 0);
    assert_eq!(view.status.problem, None);
    assert!(view.status.last_sent_at.is_some());
}

#[test]
fn another_account_is_connected_only_once_the_user_agrees_to_drop_the_plays() {
    let app = app(working);
    let (library, song) = app.library();
    app.connect();
    app.fake.answer(|_| error(403, 9));
    app.play(&library, &song);
    app.wait_for("the refusal", |v| v.status.problem.is_some());
    app.fake.answer(|r| match r.method() {
        "auth.getSession" => fake::session("someone-else"),
        _ => working(r),
    });
    let asked = ConnectingView::OtherAccount {
        account: "someone-else".into(),
        waiting: 1,
    };

    app.lastfm.connect(None).unwrap();
    app.wait_for("the question", |v| v.connecting.as_ref() == Some(&asked));
    app.lastfm.cancel();
    let view = app.view();
    assert_eq!(view.status.account.as_deref(), Some(ACCOUNT));
    assert_eq!(view.status.waiting, 1);

    app.lastfm.connect(None).unwrap();
    app.wait_for("the question", |v| v.connecting.as_ref() == Some(&asked));
    app.lastfm.confirm_account().unwrap();
    let view = app.view();
    assert_eq!(view.status.account.as_deref(), Some("someone-else"));
    assert_eq!((view.status.waiting, view.status.problem), (0, None));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(app.fake.seen_of("track.scrobble").len(), 1, "never sent");
}

// ---- Now playing -----------------------------------------------------------------------

#[test]
fn the_playing_song_is_shown_only_once_that_is_turned_on() {
    let app = app(working);
    let (library, song) = app.library();
    app.connect();
    let play = || {
        app.lastfm.now_playing(&library, song.clone());
        // The Library thread has looked it up.
        library.call(|_| ()).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        app.fake.seen_of("track.updateNowPlaying").len()
    };
    assert_eq!(play(), 0);
    app.lastfm.set_show_now_playing(true).unwrap();
    app.lastfm.set_send_plays(false).unwrap();
    assert_eq!(play(), 0);
    app.lastfm.set_send_plays(true).unwrap();
    play();
    let sent = app
        .fake
        .wait_for("track.updateNowPlaying", |seen| !seen.is_empty());
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].get("artist"), "Charli xcx");
    assert_eq!(sent[0].get("track"), "Guess");

    // Refused: the user hears of it, and it isn't tried again.
    app.fake.answer(|_| error(403, 9));
    play();
    app.wait_for("the refusal", |v| v.status.problem.is_some());
    assert_eq!(play(), 2);
}

#[test]
fn only_the_latest_song_is_shown_after_a_slow_answer() {
    let app = app(working);
    let (library, song) = app.library();
    app.connect();
    app.lastfm.set_show_now_playing(true).unwrap();
    app.fake.answer(|_| Reply::Hang(Duration::from_millis(500)));
    let show = || app.lastfm.now_playing(&library, song.clone());
    show();
    app.fake
        .wait_for("track.updateNowPlaying", |seen| seen.len() == 1);
    let started = Instant::now();
    for _ in 0..5 {
        show();
    }
    library.call(|_| ()).unwrap();
    assert!(started.elapsed() < Duration::from_millis(400), "waited");
    app.fake
        .wait_for("track.updateNowPlaying", |seen| seen.len() == 2);
    std::thread::sleep(Duration::from_millis(900));
    assert_eq!(app.fake.seen_of("track.updateNowPlaying").len(), 2);
}

#[test]
fn disconnecting_drops_what_waits_and_removing_the_key_forgets_everything() {
    let app = app(working);
    let (library, song) = app.library();
    app.connect();
    app.fake.answer(|_| Reply::Drop);
    app.play(&library, &song);
    app.wait_for("trying again later", |v| v.retrying);

    app.lastfm.disconnect(false).unwrap();
    let view = app.view();
    assert!(view.status.has_key);
    assert_eq!((view.status.account, view.status.waiting), (None, 0));

    app.lastfm.disconnect(true).unwrap();
    assert_eq!(app.view().status, Status::default());
}

#[test]
fn nothing_the_ui_gets_holds_a_key_secret_token_or_session() {
    let app = app(working);
    app.connect();
    app.fake.answer(|_| error(403, 13));
    let (library, song) = app.library();
    app.play(&library, &song);
    app.wait_for("the refusal", |v| v.status.problem.is_some());
    app.lastfm.connect(None).unwrap();
    app.wait_for("the refusal", |v| v.connect_error.is_some());
    let mut shown = app.announced.lock().unwrap().clone();
    shown.push(format!("{:?}", app.view()));
    assert!(shown.len() > 3);
    for text in shown {
        for secret in [KEY, SECRET, TOKEN, SESSION] {
            assert!(!text.contains(secret), "{text}");
        }
    }
}
