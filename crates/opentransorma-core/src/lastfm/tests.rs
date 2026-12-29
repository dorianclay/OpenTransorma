//! Sending Plays against a pretend Last.fm on this machine. Nothing here contacts the
//! real one.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

use md5::{Digest, Md5};
use uuid::Uuid;

use super::api::{ApiError, Client};
use super::connect::{Attempt, ConnectError, Connected, Page, connect};
use super::sender::{DAILY_LIMIT_HOLD, FIRST_BACKOFF, MAX_BACKOFF, Sender, Step};
use super::waiting::MAX_AGE_MS;
use super::*;
use crate::library::{Library, Opened};
use crate::lookup::http::UreqHttp;
use crate::plays::Moment;

#[path = "../../tests/fake_lastfm/mod.rs"]
mod fake;
use fake::{ACCOUNT, FakeLastfm, KEY, Reply, SECRET, SESSION, TOKEN, error, scrobbles, working};

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// When the account is connected in these tests.
const CONNECTED: i64 = 1_800_000_000_000;

fn client(fake: &FakeLastfm) -> Arc<Client> {
    let http = Arc::new(UreqHttp::without_proxy());
    Arc::new(Client::at(http, &fake.address, Duration::ZERO))
}

fn api_key() -> ApiKey {
    ApiKey::new(KEY, SECRET).unwrap()
}

fn session_of(account: &str) -> api::Session {
    api::Session {
        account: account.into(),
        key: Secret::new(SESSION),
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    app: AppData,
    fake: FakeLastfm,
    sender: Sender,
    now: Moment,
}

/// A device connected as [`ACCOUNT`], an hour later.
fn connected(reply: impl Fn(&fake::Request) -> Reply + Send + Sync + 'static) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let app = AppData::at(dir.path());
    LastfmSettings::update(&app, |s| s.key = Some(api_key())).unwrap();
    let done = connect(&app, &session_of(ACCOUNT), CONNECTED, false).unwrap();
    assert_eq!(done, Connected::Done);
    let fake = FakeLastfm::start(reply);
    Fixture {
        _dir: dir,
        app,
        sender: Sender::new(client(&fake)),
        fake,
        now: Moment {
            instant: Instant::now(),
            utc_ms: CONNECTED + 60 * 60 * 1000,
            tz_offset_min: 60,
        },
    }
}

fn play(title: &str, started_at: i64) -> Play {
    Play {
        id: Uuid::now_v7(),
        song_id: None,
        started_at,
        tz_offset_min: 60,
        played_ms: 200_000,
        duration_ms: 200_400,
        device_id: Uuid::nil(),
        artist: Some("Charli xcx, Billie Eilish".into()),
        artists: vec!["Charli xcx".into(), "Billie Eilish".into()],
        title: Some(title.into()),
        album: Some("Album".into()),
        album_artist: Some("Charli XCX".into()),
    }
}

fn heard_at(started_at: i64) -> HeardPlay {
    HeardPlay {
        path: PathBuf::from("/m/a.flac"),
        started_at,
        tz_offset_min: 60,
        played_ms: 200_000,
        duration_ms: Some(200_000),
    }
}

impl Fixture {
    /// Makes a Play as the app does: decides whether it is sent, then keeps it.
    fn made(&self, play: &Play) {
        if let Some(to) = destination(&self.app, &heard_at(play.started_at)) {
            keep(&self.app, to, play);
        }
    }

    /// Plays titled as given, a second apart in that order.
    fn made_all(&self, titles: &[&str]) {
        for (i, title) in titles.iter().enumerate() {
            self.made(&play(title, CONNECTED + i as i64 * 1000));
        }
    }

    fn step(&mut self) -> Step {
        self.sender.step(&self.app, self.now)
    }

    /// Steps until there is nothing to do right now.
    fn settle(&mut self) -> Step {
        for _ in 0..500 {
            match self.step() {
                Step::Again => {}
                step => return step,
            }
        }
        panic!("never settled: {:?}", self.fake.seen().len());
    }

    fn pass(&mut self, time: Duration) {
        self.now = self.now.after_ms(time.as_millis() as u64);
    }

    fn status(&self) -> Status {
        status(&self.app, self.now.utc_ms).unwrap()
    }

    /// The Titles in each scrobble so far.
    fn sent(&self) -> Vec<Vec<String>> {
        self.fake
            .seen_of("track.scrobble")
            .iter()
            .map(|r| r.titles().into_iter().map(str::to_owned).collect())
            .collect()
    }

    fn change(&self, change: impl FnOnce(&mut Connection)) {
        LastfmSettings::update(&self.app, |s| change(s.connection.as_mut().unwrap())).unwrap();
    }
}

// ---- Requests ------------------------------------------------------------------------

#[test]
fn a_scrobble_is_a_signed_form_with_everything_the_spec_says_and_nothing_else() {
    let mut f = connected(working);
    f.made(&play("Guess & \"more\" é", CONNECTED + 1_999));
    assert_eq!(f.settle(), Step::Idle);

    let request = f.fake.seen().remove(0);
    assert_eq!(request.verb, "POST");
    assert_eq!(request.target, "/2.0/", "nothing in the address");
    assert_eq!(
        request.headers["user-agent"],
        crate::lookup::http::user_agent()
    );
    let mut params = request.params.clone();
    let signature = params.remove("api_sig").unwrap();
    assert_eq!(params.remove("format").as_deref(), Some("json"));
    let mut signed: String = params.iter().map(|(k, v)| format!("{k}{v}")).collect();
    signed.push_str(SECRET);
    let expected: String = Md5::digest(signed.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(signature, expected);

    let started = (CONNECTED / 1000 + 1).to_string();
    let expected = [
        ("album[0]", "Album"),
        ("api_key", KEY),
        ("artist[0]", "Charli xcx"),
        ("duration[0]", "200"),
        ("method", "track.scrobble"),
        ("sk", SESSION),
        ("timestamp[0]", &started),
        ("track[0]", "Guess & \"more\" é"),
    ];
    let sent: Vec<(&str, &str)> = params
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    assert_eq!(sent, expected);
}

#[test]
fn only_the_first_artist_is_sent_and_the_album_artist_only_when_it_differs() {
    let track = |artists: &[&str], album_artist: Option<&str>| {
        let artists: Vec<String> = artists.iter().map(|a| (*a).to_owned()).collect();
        Track::new(&artists, Some("T"), Some(" "), album_artist, 0).unwrap()
    };
    let one = track(
        &["Tyler, The Creator", "Kali Uchis"],
        Some("Various Artists"),
    );
    assert_eq!(one.artist, "Tyler, The Creator");
    assert_eq!(one.album_artist.as_deref(), Some("Various Artists"));
    assert_eq!((one.album, one.duration_s), (None, None));
    assert_eq!(track(&["Beyoncé"], Some("beyonce")).album_artist, None);
    assert_eq!(track(&["Beyoncé"], None).album_artist, None);
}

#[test]
fn now_playing_sends_the_same_names_without_a_time() {
    let fake = FakeLastfm::start(working);
    let track = Track::of_play(&play("Guess", CONNECTED)).unwrap();
    client(&fake)
        .update_now_playing(&api_key(), &Secret::new(SESSION), &track)
        .unwrap();
    let request = fake.seen().remove(0);
    assert_eq!(request.method(), "track.updateNowPlaying");
    assert_eq!(request.get("artist"), "Charli xcx");
    assert_eq!(request.get("track"), "Guess");
    assert_eq!(request.get("album"), "Album");
    assert_eq!(request.get("duration"), "200");
    assert!(!request.params.keys().any(|k| k.contains("timestamp")));
}

#[test]
fn now_playing_is_sent_only_while_both_switches_are_on_and_never_again() {
    let f = connected(working);
    let track = Track::of_play(&play("Guess", CONNECTED)).unwrap();
    let show = || now_playing::show(&f.app, &client(&f.fake), &track).unwrap();
    let sent = || f.fake.seen_of("track.updateNowPlaying").len();
    assert!(!now_playing::is_on(&f.app), "off until turned on");
    show();
    assert_eq!(sent(), 0);

    set_show_now_playing(&f.app, true).unwrap();
    assert!(now_playing::is_on(&f.app));
    show();
    assert_eq!(sent(), 1);

    set_send_plays(&f.app, false, CONNECTED + 1).unwrap();
    assert!(!now_playing::is_on(&f.app));
    show();
    assert_eq!(sent(), 1);
    set_send_plays(&f.app, true, CONNECTED + 2).unwrap();

    // Trouble that passes: one try, and nothing for the user to fix.
    let trouble: [fn() -> Reply; 3] = [|| Reply::Drop, || error(500, 11), || error(429, 29)];
    for reply in trouble {
        f.fake.answer(move |_| reply());
        let before = sent();
        show();
        assert_eq!(sent(), before + 1);
        assert_eq!(f.status().problem, None);
    }
    assert_eq!(f.status().waiting, 0);

    // A refused session needs the user, as for a Play.
    f.fake.answer(|_| error(403, 9));
    show();
    assert_eq!(f.status().problem, Some(Problem::SignIn));
    let before = sent();
    show();
    assert_eq!(sent(), before);
}

// ---- Which Plays -----------------------------------------------------------------------

#[test]
fn plays_from_before_connecting_are_never_sent() {
    let mut f = connected(working);
    // Heard partly after connecting, but started before.
    f.made(&play("Before", CONNECTED - 1));
    f.made(&play("After", CONNECTED));
    f.settle();
    assert_eq!(f.sent(), [["After"]]);

    let not_connected = AppData::at(f.app.dir().join("another-device"));
    assert_eq!(destination(&not_connected, &heard_at(CONNECTED)), None);
}

#[test]
fn plays_made_while_sending_is_off_are_never_sent_and_waiting_ones_stay() {
    let mut f = connected(working);
    f.made(&play("Waiting", CONNECTED));
    set_send_plays(&f.app, false, CONNECTED + 1).unwrap();
    f.made(&play("Private", CONNECTED + 1));
    assert_eq!(f.settle(), Step::Idle);
    assert!(f.sent().is_empty());
    assert_eq!(f.status().waiting, 1);

    set_send_plays(&f.app, true, CONNECTED + 2).unwrap();
    f.made(&play("Later", CONNECTED + 2));
    f.settle();
    assert_eq!(f.sent(), [["Waiting", "Later"]]);
}

/// Turning **Send plays** on partway through a Song must not send what was started in
/// private.
#[test]
fn a_play_started_while_sending_was_off_is_never_sent() {
    let mut f = connected(working);
    set_send_plays(&f.app, false, CONNECTED + 10_000).unwrap();
    set_send_plays(&f.app, true, CONNECTED + 60_000).unwrap();
    // On already: nothing changes for a Song under way.
    set_send_plays(&f.app, true, CONNECTED + 90_000).unwrap();
    f.made(&play("Started in private", CONNECTED + 59_999));
    f.made(&play("After", CONNECTED + 60_000));
    f.settle();
    assert_eq!(f.sent(), [["After"]]);
}

#[test]
fn plays_without_a_title_or_an_artist_are_not_sent() {
    let mut f = connected(working);
    let untitled = Play {
        title: None,
        ..play("", CONNECTED)
    };
    let unknown = Play {
        artist: None,
        artists: Vec::new(),
        ..play("No artist", CONNECTED)
    };
    // Recorded before Plays kept their Artists one by one.
    let old = Play {
        artists: Vec::new(),
        ..play("Old", CONNECTED)
    };
    for play in [&untitled, &unknown, &old, &play("  ", CONNECTED)] {
        f.made(play);
    }
    assert_eq!(f.status().waiting, 0);
    f.settle();
    assert!(f.sent().is_empty());
}

#[test]
fn a_recorded_play_waits_whatever_library_it_is_in_read_only_ones_included() {
    let f = connected(working);
    let music = f.app.dir().join("Music");
    std::fs::create_dir(&music).unwrap();
    let music = music.canonicalize().unwrap();
    let elsewhere = AppData::at(f.app.dir().join("another-device")).with_device_name("Other");
    let mut theirs = Library::create(&elsewhere, &music).unwrap();
    theirs
        .conn()
        .execute_batch(
            "INSERT INTO song (id, root_folder_id, rel_path, first_seen_at, last_seen_at,
                               duration_ms, title)
                 VALUES (x'00000000000000000000000000000001', 1, 'a.flac', 0, 0, 200000,
                         'Song');
             INSERT INTO tag (song_id, field, ord, value)
                 VALUES (x'00000000000000000000000000000001', 'ARTIST', 0,
                         'Tyler, The Creator, Kali Uchis');",
        )
        .unwrap();
    crate::facets::add_split_exception(&theirs, "ARTIST", "Tyler, The Creator").unwrap();
    theirs.publish().unwrap();
    let Opened::LeaseHeld(held) = Library::open_folder(&f.app, &music).unwrap() else {
        panic!("the other device holds the lease");
    };
    let library = held.open_read_only().unwrap();
    assert!(library.is_read_only());

    let heard = HeardPlay {
        path: music.join("a.flac"),
        ..heard_at(CONNECTED + 5)
    };
    let to = destination(&f.app, &heard);
    let play = library.record_play_to(&f.app, &heard, to).unwrap().unwrap();
    // Not sent when the app didn't say so.
    library.record_play(&f.app, &heard).unwrap();

    let connection = LastfmSettings::load(&f.app).unwrap().connection.unwrap();
    let waiting = Waiting::open(&f.app).unwrap();
    let due = waiting.due(connection.id, i64::MAX, 50).unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].id, play.id);
    assert_eq!(due[0].track.artist, "Tyler, The Creator");
    assert_eq!(due[0].track.title, "Song");
    // "Now playing" says the same.
    let playing = library.lastfm_track(&heard.path).unwrap();
    assert_eq!(playing.as_ref(), Some(&due[0].track));
    assert_eq!(library.lastfm_track(&music.join("b.flac")).unwrap(), None);
}

// ---- Waiting and sending again ----------------------------------------------------------

#[test]
fn plays_go_out_oldest_first_at_most_50_at_a_time() {
    let mut f = connected(working);
    let titles: Vec<String> = (0..60).map(|i| format!("{i:02}")).collect();
    for (i, title) in titles.iter().enumerate().rev() {
        f.made(&play(title, CONNECTED + i as i64 * 1000));
    }
    assert_eq!(f.status().waiting, 60);
    f.settle();
    let sent = f.sent();
    assert_eq!(sent.iter().map(Vec::len).collect::<Vec<_>>(), [50, 10]);
    assert_eq!(sent.concat(), titles);
    let status = f.status();
    assert_eq!(status.waiting, 0);
    assert_eq!(status.last_sent_at, Some(f.now.utc_ms));
}

#[test]
fn waiting_plays_survive_a_restart_and_a_dropped_connection() {
    let mut f = connected(|_| Reply::Drop);
    f.made_all(&["A", "B"]);
    assert_eq!(f.step(), Step::Wait(FIRST_BACKOFF));
    assert!(f.sender.is_retrying());
    assert_eq!(f.status().waiting, 2);
    // Not before the wait is over, even when another Play is made.
    f.made(&play("C", CONNECTED + 9_000));
    assert!(matches!(f.step(), Step::Wait(_)));
    assert_eq!(f.sent().len(), 1);

    // The app starts again.
    f.sender = Sender::new(client(&f.fake));
    f.fake.answer(working);
    f.settle();
    assert_eq!(f.sent(), [vec!["A", "B"], vec!["A", "B", "C"]]);
    assert_eq!(f.status().waiting, 0);
    assert!(!f.sender.is_retrying());
}

#[test]
fn plays_are_given_up_after_14_days() {
    let mut f = connected(working);
    f.made_all(&["Old", "New"]);
    f.now.utc_ms = CONNECTED + MAX_AGE_MS + 1;
    assert_eq!(f.status().waiting, 1);
    f.settle();
    assert_eq!(f.sent(), [["New"]]);
}

#[test]
fn only_one_copy_of_the_app_sends_at_a_time() {
    let mut f = connected(working);
    f.made_all(&["A"]);
    f.settle();
    let lock = std::fs::File::options()
        .write(true)
        .open(f.app.dir().join("lastfm").join("sending.lock"))
        .unwrap();
    lock.lock().unwrap();
    f.made(&play("B", CONNECTED + 1));
    assert!(matches!(f.step(), Step::Wait(_)));
    assert_eq!(f.sent().len(), 1);
    drop(lock);
    f.settle();
    assert_eq!(f.sent().len(), 2);
}

// ---- Every row of the spec's answer table -------------------------------------------------

#[test]
fn accepted_or_ignored_for_names_or_age_is_done() {
    let mut f = connected(|_| scrobbles(&[0, 1, 2, 3, 4]));
    f.made_all(&["A", "B", "C", "D", "E"]);
    assert_eq!(f.settle(), Step::Idle);
    assert_eq!(f.sent().len(), 1);
    assert_eq!(f.status().waiting, 0);
}

#[test]
fn an_answer_about_one_play_is_an_object_rather_than_a_list() {
    let mut f = connected(|_| scrobbles(&[5]));
    f.made_all(&["A"]);
    f.settle();
    assert_eq!(f.status().waiting, 1, "its ignored code was read");
    assert_eq!(f.status().last_sent_at, None);
}

#[test]
fn ignored_for_the_daily_limit_waits_for_the_next_day() {
    let mut f = connected(|_| scrobbles(&[0, 5, 5]));
    f.made_all(&["A", "B", "C"]);
    assert_eq!(f.settle(), Step::Wait(DAILY_LIMIT_HOLD));
    assert!(!f.sender.is_retrying(), "Last.fm was reached");
    // Nothing else is tried meanwhile, not even after a restart or a new Play.
    f.made(&play("D", CONNECTED + 9_000));
    f.sender = Sender::new(client(&f.fake));
    f.pass(Duration::from_secs(23 * 60 * 60));
    assert_eq!(f.settle(), Step::Wait(Duration::from_secs(60 * 60)));
    f.fake.answer(working);
    f.pass(Duration::from_secs(60 * 60));
    f.settle();
    assert_eq!(f.sent(), [vec!["A", "B", "C"], vec!["B", "C", "D"]]);
}

#[test]
fn trouble_at_last_fm_waits_with_a_growing_delay() {
    // Both statuses: Last.fm answers a rate limit with an HTTP 200.
    for (status, code) in [(500, 8), (503, 11), (503, 16), (200, 29)] {
        let mut f = connected(move |_| error(status, code));
        f.made_all(&["A", "B"]);
        let mut delay = FIRST_BACKOFF;
        for _ in 0..9 {
            assert_eq!(f.step(), Step::Wait(delay), "error {code}");
            f.pass(delay - Duration::from_millis(1));
            assert_eq!(f.step(), Step::Wait(Duration::from_millis(1)));
            f.pass(Duration::from_millis(1));
            delay = (delay * 2).min(MAX_BACKOFF);
        }
        assert_eq!(delay, MAX_BACKOFF);
        assert_eq!(f.status().problem, None);
        f.fake.answer(working);
        f.settle();
        let sent = f.sent();
        assert_eq!(sent.len(), 10);
        assert!(
            sent.iter().all(|s| s == &["A", "B"]),
            "never split: {sent:?}"
        );
        assert_eq!(f.status().waiting, 0);
    }
}

#[test]
fn a_longer_wait_last_fm_asks_for_is_respected() {
    let body = r#"{"error":29,"message":""}"#;
    let mut f = connected(|_| Reply::RetryAfter(429, body.into(), 600));
    f.made_all(&["A"]);
    assert_eq!(f.step(), Step::Wait(Duration::from_secs(600)));
}

#[test]
fn a_refused_session_or_key_stops_sending_until_the_user_fixes_it() {
    for (status, code, problem) in [
        (403, 9, Problem::SignIn),
        (200, 10, Problem::ApiKey),
        (403, 13, Problem::Secret),
        (403, 26, Problem::Suspended),
    ] {
        let mut f = connected(move |_| error(status, code));
        f.made_all(&["A"]);
        assert_eq!(f.settle(), Step::Idle);
        assert_eq!(f.status().problem, Some(problem));
        assert!(!f.sender.is_retrying());
        // Plays made meanwhile wait too; nothing is asked again, even after a restart.
        f.made(&play("B", CONNECTED + 1_000));
        f.sender = Sender::new(client(&f.fake));
        f.pass(Duration::from_secs(3600));
        assert_eq!(f.settle(), Step::Idle);
        assert_eq!(f.sent().len(), 1);

        // Connected again as the same account: everything goes out.
        f.fake.answer(working);
        Attempt::start(&client(&f.fake), &f.app, None).unwrap();
        connect(&f.app, &session_of("Tester"), f.now.utc_ms, false).unwrap();
        assert_eq!(f.status().problem, None);
        f.settle();
        assert_eq!(f.sent()[1], ["A", "B"]);
    }
}

#[test]
fn a_batch_with_a_bad_play_is_sent_again_one_by_one_and_only_the_bad_one_given_up() {
    for code in [6, 7] {
        let mut f = connected(move |r| match r.titles().contains(&"Bad") {
            true => error(400, code),
            false => working(r),
        });
        f.made_all(&["A", "Bad", "B"]);
        assert_eq!(f.settle(), Step::Idle);
        assert_eq!(
            f.sent(),
            [vec!["A", "Bad", "B"], vec!["A"], vec!["Bad"], vec!["B"]]
        );
        assert_eq!(f.status().waiting, 0);
        // Then in batches again.
        f.made(&play("C", CONNECTED + 8_000));
        f.made(&play("D", CONNECTED + 9_000));
        f.settle();
        assert_eq!(f.sent()[4], ["C", "D"]);
    }
}

#[test]
fn anything_else_waits_and_does_not_hold_up_the_rest() {
    // An unknown error code, and an answer that isn't the API's at all.
    let replies: [fn() -> Reply; 2] = [
        || error(400, 99),
        || Reply::Body(500, "<html>Oops</html>".into()),
    ];
    for reply in replies {
        let mut f = connected(move |r| match r.titles().contains(&"Odd") {
            true => reply(),
            false => working(r),
        });
        f.made_all(&["Odd", "A", "B", "C"]);
        assert_eq!(f.settle(), Step::Wait(FIRST_BACKOFF));
        assert_eq!(f.status().waiting, 4);
        // A few tries later the others are through; the odd one keeps waiting.
        for _ in 0..4 {
            f.pass(MAX_BACKOFF);
            f.settle();
        }
        assert_eq!(f.status().waiting, 1);
        assert_eq!(f.status().problem, None);
        // Until it is too old.
        f.pass(Duration::from_millis(MAX_AGE_MS as u64));
        assert_eq!(f.settle(), Step::Idle);
        assert_eq!(f.status().waiting, 0);
    }
}

#[test]
fn an_unknown_ignored_code_waits_by_itself() {
    let mut f = connected(|r| {
        let codes: Vec<i64> = r
            .titles()
            .iter()
            .map(|t| if *t == "Odd" { 77 } else { 0 })
            .collect();
        scrobbles(&codes)
    });
    f.made_all(&["Odd", "A"]);
    assert_eq!(f.settle(), Step::Wait(FIRST_BACKOFF));
    f.made(&play("B", CONNECTED + 9_000));
    f.settle();
    assert_eq!(f.sent(), [vec!["Odd", "A"], vec!["B"]]);
    f.pass(FIRST_BACKOFF);
    assert_eq!(f.settle(), Step::Wait(FIRST_BACKOFF * 2));
    assert_eq!(f.sent()[2], ["Odd"]);
}

// ---- Connecting ------------------------------------------------------------------------

#[test]
fn connecting_asks_until_access_is_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let app = AppData::at(dir.path());
    let fake = FakeLastfm::start(|r| match r.method() {
        "auth.getSession" => error(403, 14),
        _ => working(r),
    });
    let client = client(&fake);
    assert!(matches!(
        Attempt::start(&client, &app, None),
        Err(ConnectError::NoKey)
    ));
    let attempt = Attempt::start(&client, &app, Some(api_key())).unwrap();
    assert_eq!(attempt.ask(&client).unwrap(), None);
    // Giving up here leaves only the key.
    let status = status(&app, CONNECTED).unwrap();
    assert!(status.has_key);
    assert_eq!(status.account, None);

    fake.answer(working);
    let session = attempt.ask(&client).unwrap().unwrap();
    assert_eq!(session, session_of(ACCOUNT));
    assert_eq!(fake.seen_of("auth.getSession")[1].get("token"), TOKEN);
    assert_eq!(
        attempt.page().address(),
        format!("https://www.last.fm/api/auth/?api_key={KEY}&token={TOKEN}")
    );
}

#[test]
fn a_refused_key_is_not_saved_over_the_one_there_is() {
    let f = connected(|_| error(403, 10));
    let wrong = ApiKey::new(" another-fake-key ", "another-fake-secret").unwrap();
    let refused = Attempt::start(&client(&f.fake), &f.app, Some(wrong)).unwrap_err();
    let ConnectError::Api(e) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(e.problem(), Some(Problem::ApiKey));
    assert_eq!(f.fake.seen()[0].get("api_key"), "another-fake-key");
    let settings = LastfmSettings::load(&f.app).unwrap();
    assert_eq!(settings.key, Some(api_key()));
    assert!(ApiKey::new(KEY, "  ").is_none());
}

#[test]
fn another_account_never_gets_this_ones_plays() {
    let mut f = connected(|_| error(403, 9));
    f.made_all(&["Mine", "Mine too"]);
    f.settle();
    f.fake.answer(working);

    let other = session_of("someone-else");
    let asked = connect(&f.app, &other, f.now.utc_ms, false).unwrap();
    assert_eq!(asked, Connected::WouldDrop { waiting: 2 });
    assert_eq!(f.status().account.as_deref(), Some(ACCOUNT), "not yet");
    assert_eq!(f.status().waiting, 2);

    let done = connect(&f.app, &other, f.now.utc_ms, true).unwrap();
    assert_eq!(done, Connected::Done);
    let status = f.status();
    assert_eq!(status.account.as_deref(), Some("someone-else"));
    assert_eq!((status.waiting, status.last_sent_at), (0, None));
    f.settle();
    assert_eq!(f.sent().len(), 1, "only the refused one, as before");
}

#[test]
fn plays_left_by_an_interrupted_disconnect_are_dropped_not_sent() {
    let mut f = connected(working);
    f.made_all(&["Mine"]);
    // Decided before disconnecting, recorded after.
    let to = destination(&f.app, &heard_at(CONNECTED + 1)).unwrap();
    // The settings changed, then the app was killed before the Plays were dropped.
    LastfmSettings::update(&f.app, |s| s.connection = None).unwrap();
    connect(&f.app, &session_of("someone-else"), CONNECTED, true).unwrap();
    keep(&f.app, to, &play("Late", CONNECTED + 1));
    assert_eq!(f.settle(), Step::Idle);
    assert!(f.fake.seen().is_empty());
}

#[test]
fn disconnecting_drops_the_waiting_plays_and_keeps_the_key() {
    let mut f = connected(working);
    f.made_all(&["A"]);
    disconnect(&f.app).unwrap();
    let expected = Status {
        has_key: true,
        ..Status::default()
    };
    assert_eq!(f.status(), expected);
    assert_eq!(f.settle(), Step::Idle);
    // Connecting again doesn't bring them back.
    connect(&f.app, &session_of(ACCOUNT), f.now.utc_ms, false).unwrap();
    f.settle();
    assert!(f.fake.seen().is_empty());

    remove_key(&f.app).unwrap();
    assert_eq!(f.status(), Status::default());
    let device = std::fs::read_to_string(f.app.dir().join("device.json")).unwrap();
    for secret in [KEY, SECRET, SESSION] {
        assert!(!device.contains(secret));
    }
}

#[test]
fn a_problem_found_with_an_older_session_is_not_noted_on_a_new_one() {
    let f = connected(working);
    let settings = LastfmSettings::load(&f.app).unwrap();
    f.change(|c| c.session = Secret::new("newer-fake-session"));
    let used = settings.connection.unwrap();
    note_problem(&f.app, &api_key(), &used, Problem::SignIn).unwrap();
    assert_eq!(f.status().problem, None);
}

#[test]
fn only_last_fms_own_pages_are_opened_whatever_the_key_holds() {
    let page = Page::Allow {
        key: Secret::new("x&cb=https://evil.example/ \"%^|"),
        token: Secret::new("t#@"),
    };
    assert_eq!(
        page.address(),
        "https://www.last.fm/api/auth/?api_key=x%26cb%3Dhttps%3A%2F%2Fevil.example%2F%20%22%25\
         %5E%7C&token=t%23%40"
    );
    assert_eq!(
        Page::CreateKey.address(),
        "https://www.last.fm/api/account/create"
    );
}

// ---- Nothing secret gets out --------------------------------------------------------------

/// Every line logged by this test program, at every level.
static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        if let Ok(mut lines) = LOGGED.lock() {
            lines.push(format!("{} {}", record.target(), record.args()));
        }
    }
    fn flush(&self) {}
}

#[test]
fn no_key_secret_token_or_session_is_ever_logged_or_shown() {
    static LOGGER: Once = Once::new();
    LOGGER.call_once(|| {
        log::set_logger(&Capture).unwrap();
        log::set_max_level(log::LevelFilter::Debug);
    });
    // Different from the other tests', whose lines are captured too.
    let secrets = ["hush-key", "hush-secret", "hush-token", "hush-session"];
    let key = ApiKey::new(secrets[0], secrets[1]).unwrap();
    let mut shown = Vec::new();

    let mut f = connected(|r| match r.method() {
        "auth.getToken" => Reply::Body(200, r#"{"token":"hush-token"}"#.into()),
        // Even if Last.fm repeats them in an error.
        "auth.getSession" => Reply::Body(403, r#"{"error":4,"message":"hush-token"}"#.into()),
        _ => Reply::Drop,
    });
    let client = client(&f.fake);
    let attempt = Attempt::start(&client, &f.app, Some(key)).unwrap();
    shown.push(format!("{attempt:?} {:?}", attempt.page()));
    let e = attempt.ask(&client).unwrap_err();
    shown.push(format!("{e} {e:?}"));

    let session = api::Session {
        account: ACCOUNT.into(),
        key: Secret::new(secrets[3]),
    };
    shown.push(format!("{session:?}"));
    connect(&f.app, &session, CONNECTED, false).unwrap();
    for reply in [
        (|_| Reply::Drop) as fn(&fake::Request) -> Reply,
        |_| Reply::Body(500, "hush-session".into()),
        |_| error(400, 99),
        |_| error(400, 6),
        |_| error(403, 9),
    ] {
        f.made(&play("A", CONNECTED));
        f.fake.answer(reply);
        f.step();
        f.pass(MAX_BACKOFF);
    }
    assert_eq!(f.fake.seen_of("track.scrobble")[0].get("sk"), secrets[3]);
    let offline = Client::at(
        Arc::new(UreqHttp::without_proxy()),
        "http://127.0.0.1:1/",
        Duration::ZERO,
    );
    let e = offline
        .scrobble(
            LastfmSettings::load(&f.app).unwrap().key.as_ref().unwrap(),
            &session.key,
            &[],
        )
        .unwrap_err();
    assert!(matches!(e, ApiError::Unreachable(_)));
    shown.push(format!("{e} {e:?}"));

    shown.push(format!("{:?}", LastfmSettings::load(&f.app).unwrap()));
    shown.push(serde_json::to_string(&f.status()).unwrap());
    shown.extend(LOGGED.lock().unwrap().iter().cloned());
    assert!(
        shown.iter().any(|s| s.contains("Last.fm refused the app")),
        "the log was captured"
    );
    for text in &shown {
        for secret in secrets {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }
    // They are kept for this device alone, in device.json.
    let device = std::fs::read_to_string(f.app.dir().join("device.json")).unwrap();
    assert!(device.contains(secrets[3]));
}

#[test]
fn a_day_is_a_day() {
    assert_eq!(DAILY_LIMIT_HOLD.as_millis() as i64, DAY_MS);
    assert_eq!(MAX_AGE_MS, 14 * DAY_MS);
}
