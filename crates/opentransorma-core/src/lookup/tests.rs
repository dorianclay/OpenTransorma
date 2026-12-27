//! Lookup against a local mock of MusicBrainz, the Cover Art Archive and Discogs: a tiny
//! HTTP server on 127.0.0.1 that records every request. Nothing here contacts the real
//! services.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use percent_encoding::percent_decode_str;
use rusqlite::{Connection, params};
use uuid::Uuid;

use super::http::{HttpResponse, UreqHttp};
use super::matching::{LocalTrack, similarity, tolerance_ms};
use super::*;
use crate::library::Library;
use crate::tag_editor::FieldChange;

const TOKEN: &str = "secret-discogs-token";

// ---- The mock server ------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Seen {
    /// Path and query, as sent.
    target: String,
    /// Header names in lower case.
    headers: HashMap<String, String>,
}

impl Seen {
    fn path(&self) -> &str {
        self.target.split('?').next().unwrap()
    }

    /// The query's parameters, decoded.
    fn params(&self) -> Vec<(String, String)> {
        let Some((_, query)) = self.target.split_once('?') else {
            return Vec::new();
        };
        query
            .split('&')
            .map(|kv| {
                let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
                let decode = |s: &str| {
                    percent_decode_str(&s.replace('+', "%2B"))
                        .decode_utf8()
                        .unwrap()
                        .into_owned()
                };
                (decode(k), decode(v))
            })
            .collect()
    }
}

type Reply = (u16, Vec<(String, String)>, Vec<u8>);

struct Mock {
    base: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Mock {
    /// Answers each request with `reply(path)`; `None` is a 404.
    fn start(reply: impl Fn(&str, &str) -> Option<Reply> + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let log = Arc::clone(&seen);
        let host = base.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    continue;
                }
                let target = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let mut headers = HashMap::new();
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).is_err() || h.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
                    }
                }
                log.lock().unwrap().push(Seen {
                    target: target.clone(),
                    headers,
                });
                let path = target.split('?').next().unwrap().to_owned();
                let (status, extra, body) =
                    reply(&path, &host).unwrap_or((404, Vec::new(), b"{}".to_vec()));
                let mut head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                    body.len()
                );
                for (k, v) in extra {
                    head.push_str(&format!("{k}: {v}\r\n"));
                }
                head.push_str("\r\n");
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        Self { base, seen }
    }

    fn endpoints(&self) -> Endpoints {
        Endpoints {
            musicbrainz: format!("{}/mb", self.base),
            coverartarchive: format!("{}/caa", self.base),
            discogs: format!("{}/discogs", self.base),
        }
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn clear(&self) {
        self.seen.lock().unwrap().clear();
    }
}

fn png() -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/src-tauri/icons/32x32.png"))
        .unwrap()
}

fn json(v: serde_json::Value) -> Option<Reply> {
    Some((200, Vec::new(), serde_json::to_vec(&v).unwrap()))
}

/// MusicBrainz, the Cover Art Archive and Discogs knowing one Album: "OK Computer" by
/// Radiohead, three tracks.
fn services(path: &str, host: &str) -> Option<Reply> {
    match path {
        "/mb/ws/2/release" => json(serde_json::json!({
            "releases": [
                {"id": "mb-ok", "score": 100, "title": "OK Computer"},
                {"id": "mb-other", "score": 30, "title": "Something else"}
            ]
        })),
        "/mb/ws/2/release/mb-ok" => json(serde_json::json!({
            "id": "mb-ok",
            "title": "OK Computer",
            "date": "2009-03-24",
            "artist-credit": [{"name": "Radiohead", "joinphrase": ""}],
            "release-group": {"first-release-date": "1997-05-21", "primary-type": "Album"},
            "cover-art-archive": {"front": true},
            "media": [{"position": 1, "tracks": [
                {"position": 1, "title": "Airbag", "length": 284_000},
                {"position": 2, "title": "Paranoid Android", "length": 383_000},
                {"position": 3, "title": "Subterranean Homesick Alien", "length": 267_000}
            ]}]
        })),
        "/mb/ws/2/recording" => json(serde_json::json!({
            "recordings": [{
                "id": "rec-1", "score": 100, "title": "Creep", "length": 238_000,
                "artist-credit": [{"name": "Radiohead"}],
                "first-release-date": "1992-09-21",
                "releases": [
                    {"title": "Pablo Honey", "status": "Official",
                     "release-group": {"primary-type": "Album", "secondary-types": []}},
                    {"title": "Creep", "status": "Official",
                     "release-group": {"primary-type": "Single"}},
                    {"title": "The Best Of", "status": "Official",
                     "release-group": {"primary-type": "Album", "secondary-types": ["Compilation"]}}
                ]
            }]
        })),
        "/caa/release/mb-ok/front-1200" => Some((200, Vec::new(), png())),
        "/discogs/database/search" => json(serde_json::json!({"results": [{"id": 123}]})),
        "/discogs/releases/123" => json(serde_json::json!({
            "id": 123,
            "title": "OK Computer",
            "artists": [{"name": "Radiohead", "anv": "", "join": ""}],
            "year": 1997,
            "genres": ["Electronic", "Rock"],
            "styles": ["Alternative Rock"],
            "tracklist": [
                {"position": "1", "type_": "track", "title": "Airbag", "duration": "4:44"},
                {"position": "2", "type_": "track", "title": "Paranoid Android", "duration": "6:23"},
                {"position": "3", "type_": "track", "title": "Subterranean Homesick Alien", "duration": "4:27"}
            ],
            "images": [{"type": "primary", "uri": format!("{host}/images/123.png")}]
        })),
        "/images/123.png" => Some((200, Vec::new(), png())),
        _ => None,
    }
}

// ---- The Library ------------------------------------------------------------------------

struct Fixture {
    _dir: tempfile::TempDir,
    app: AppData,
    library: Library,
    cache_dir: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let app = AppData::at(dir.path().join("app-data"));
    let music = dir.path().join("Music");
    std::fs::create_dir(&music).unwrap();
    let library = Library::create(&app, &music).unwrap();
    Fixture {
        cache_dir: dir.path().join("app-data").join("lookup"),
        _dir: dir,
        app,
        library,
    }
}

struct Song<'a> {
    path: &'a str,
    tags: &'a [(&'a str, &'a str)],
    track: Option<i64>,
    length_ms: i64,
}

impl Fixture {
    fn conn(&self) -> &Connection {
        self.library.conn()
    }

    fn add(&self, song: Song<'_>) -> SongId {
        let id = SongId(Uuid::now_v7());
        let get = |f: &str| {
            song.tags
                .iter()
                .find(|(k, _)| *k == f)
                .map(|(_, v)| (*v).to_owned())
        };
        self.conn()
            .execute(
                "INSERT INTO song (id, root_folder_id, rel_path, tags_state, first_seen_at,
                                   last_seen_at, duration_ms, size, mtime, title, album,
                                   album_artist, year, track_no)
                 VALUES (?1, 1, ?2, 'read', 0, 0, ?3, 1000, 1, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id.0.as_bytes(),
                    song.path,
                    song.length_ms,
                    get("TITLE"),
                    get("ALBUM"),
                    get("ALBUMARTIST"),
                    get("DATE").and_then(|d| d.parse::<i64>().ok()),
                    song.track
                ],
            )
            .unwrap();
        for (ord, (field, value)) in song.tags.iter().enumerate() {
            self.conn()
                .execute(
                    "INSERT INTO tag (song_id, field, ord, value) VALUES (?1, ?2, ?3, ?4)",
                    params![id.0.as_bytes(), field, ord as i64, value],
                )
                .unwrap();
        }
        crate::facets::derive_songs(self.conn(), &[id.0.as_bytes().to_vec()]).unwrap();
        id
    }

    /// Two Songs of OK Computer: one with a Title, one whose Title is only its file
    /// name, neither with an Album Artist, a year, a Genre or a cover.
    fn ok_computer(&self) -> (SongId, SongId) {
        let a = self.add(Song {
            path: "OK Computer/Airbag.mp3",
            tags: &[
                ("TITLE", "Airbag"),
                ("ARTIST", "Radiohead"),
                ("ALBUM", "OK Computer"),
            ],
            track: Some(1),
            length_ms: 284_500,
        });
        let b = self.add(Song {
            path: "OK Computer/02 Track.mp3",
            tags: &[("ARTIST", "Radiohead"), ("ALBUM", "OK Computer")],
            track: Some(2),
            length_ms: 382_000,
        });
        (a, b)
    }

    fn lookup(&self, mock: &Mock) -> Lookup {
        Lookup::with_intervals(
            Arc::new(UreqHttp::without_proxy()),
            mock.endpoints(),
            LookupCache::open(&self.cache_dir).unwrap(),
            [Duration::ZERO; 3],
        )
    }

    /// Looks up the next group, as the app's worker does, and records it.
    fn run(&self, lookup: &Lookup, token: Option<&str>) -> Option<Vec<SongOutcome>> {
        let mut group = next_group(&self.library).unwrap()?;
        group.check_covers();
        let found = lookup.look_up(&group, token).unwrap();
        record(&self.library, &group, &found).unwrap();
        Some(found)
    }

    fn all(&self) -> Vec<Suggestion> {
        suggestions(&self.library, 0, 1000).unwrap().items
    }
}

fn of(suggestions: &[Suggestion], song: SongId, field: Field) -> Option<Suggestion> {
    suggestions
        .iter()
        .find(|s| s.song == song && s.field == field)
        .cloned()
}

// ---- What is sent ---------------------------------------------------------------------

#[test]
fn only_artist_album_and_title_leave_the_machine() {
    let f = fixture();
    let (a, _) = f.ok_computer();
    let mock = Mock::start(services);
    let lookup = f.lookup(&mock);

    f.run(&lookup, Some(TOKEN)).unwrap();

    let seen = mock.seen();
    assert!(!seen.is_empty());
    let agent = format!(
        "OpenTransorma/{} ( https://github.com/dorianclay/OpenTransorma )",
        crate::version()
    );
    let mut paths = Vec::new();
    for request in &seen {
        paths.push(request.path().to_owned());
        // Every request names the app the same way, and nothing else about us.
        assert_eq!(
            request.headers.get("user-agent"),
            Some(&agent),
            "{request:?}"
        );
        for name in request.headers.keys() {
            assert!(
                [
                    "host",
                    "user-agent",
                    "accept",
                    "accept-encoding",
                    "authorization"
                ]
                .contains(&name.as_str()),
                "unexpected header {name} in {request:?}"
            );
        }
        // The token goes to the Discogs API only.
        let discogs_api = request.path().starts_with("/discogs/");
        assert_eq!(
            request.headers.get("authorization").cloned(),
            discogs_api.then(|| format!("Discogs token={TOKEN}")),
            "{request:?}"
        );
        // Nothing of the files: no path, file name, Song id or length.
        let everything = format!("{request:?}");
        for secret in [
            "Music",
            ".mp3",
            "Airbag.mp3",
            "284500",
            "382000",
            &a.0.to_string(),
        ] {
            assert!(!everything.contains(secret), "{secret} sent in {request:?}");
        }
        if !discogs_api {
            assert!(!everything.contains(TOKEN), "token sent in {request:?}");
        }
    }

    // The searches carry the Album title and Artist, nothing more.
    let mb_search = seen
        .iter()
        .find(|r| r.path() == "/mb/ws/2/release")
        .unwrap();
    assert_eq!(
        mb_search.params(),
        vec![
            (
                "query".into(),
                r#"release:"OK Computer" AND artist:"Radiohead""#.into()
            ),
            ("fmt".into(), "json".into()),
            ("limit".into(), "5".into()),
        ]
    );
    let discogs_search = seen
        .iter()
        .find(|r| r.path() == "/discogs/database/search")
        .unwrap();
    assert_eq!(
        discogs_search.params(),
        vec![
            ("type".into(), "release".into()),
            ("artist".into(), "Radiohead".into()),
            ("release_title".into(), "OK Computer".into()),
            ("per_page".into(), "5".into()),
        ]
    );
    // The rest only name a release the services gave us.
    let release = seen
        .iter()
        .find(|r| r.path() == "/mb/ws/2/release/mb-ok")
        .unwrap();
    assert_eq!(
        release.params(),
        vec![
            (
                "inc".into(),
                "recordings+artist-credits+release-groups".into()
            ),
            ("fmt".into(), "json".into()),
        ]
    );
    paths.sort();
    paths.dedup();
    assert_eq!(
        paths,
        [
            "/caa/release/mb-ok/front-1200",
            "/discogs/database/search",
            "/discogs/releases/123",
            "/mb/ws/2/release",
            "/mb/ws/2/release/mb-ok",
        ]
    );
}

#[test]
fn a_loose_track_is_looked_up_by_its_artist_and_title() {
    let f = fixture();
    let creep = f.add(Song {
        path: "Creep.mp3",
        tags: &[("TITLE", "Creep"), ("ARTIST", "Radiohead")],
        track: None,
        length_ms: 238_900,
    });
    let mock = Mock::start(services);
    let lookup = f.lookup(&mock);

    f.run(&lookup, None).unwrap();

    let seen = mock.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0].path(), "/mb/ws/2/recording");
    assert_eq!(
        seen[0].params()[0],
        (
            "query".into(),
            r#"recording:"Creep" AND artist:"Radiohead""#.into()
        )
    );
    let all = f.all();
    assert_eq!(of(&all, creep, Field::Date).unwrap().suggested, ["1992"]);
    // Only one studio Album holds it (the single and the compilation don't count).
    assert_eq!(
        of(&all, creep, Field::Album).unwrap().suggested,
        ["Pablo Honey"]
    );
    assert!(of(&all, creep, Field::Cover).is_none());
}

#[test]
fn a_song_with_nothing_missing_is_never_asked_about() {
    let f = fixture();
    f.add(Song {
        path: "x.mp3",
        tags: &[
            ("TITLE", "X"),
            ("ARTIST", "Y"),
            ("ALBUM", "Z"),
            ("ALBUMARTIST", "Y"),
            ("DATE", "2001"),
            ("GENRE", "Rock"),
        ],
        track: Some(1),
        length_ms: 100_000,
    });
    let mock = Mock::start(services);
    let lookup = f.lookup(&mock);
    let mut group = next_group(&f.library).unwrap().unwrap();
    // As if its file had a cover.
    group.songs[0].missing.remove(&Field::Cover);

    let found = lookup.look_up(&group, Some(TOKEN)).unwrap();

    assert_eq!(found[0].outcome, Outcome::NothingMissing);
    assert!(mock.seen().is_empty());
}

// ---- Suggestions ------------------------------------------------------------------------

#[test]
fn stores_suggestions_per_field_with_their_source() {
    let f = fixture();
    let (a, b) = f.ok_computer();
    let mock = Mock::start(services);
    let lookup = f.lookup(&mock);

    let found = f.run(&lookup, Some(TOKEN)).unwrap();
    assert!(found.iter().all(|o| o.outcome == Outcome::Matched));

    let all = f.all();
    let field = |song, field| of(&all, song, field).unwrap();
    assert_eq!(field(a, Field::AlbumArtist).suggested, ["Radiohead"]);
    assert_eq!(field(a, Field::AlbumArtist).source, Source::MusicBrainz);
    assert_eq!(field(a, Field::AlbumArtist).release_id, "mb-ok");
    assert_eq!(field(a, Field::AlbumArtist).current, Vec::<String>::new());
    // The year it first came out, not this edition's.
    assert_eq!(field(a, Field::Date).suggested, ["1997"]);
    // The Song with only a file name for a Title gets the track's, by its number and
    // length.
    assert_eq!(field(b, Field::Title).suggested, ["Paranoid Android"]);
    assert!(
        of(&all, a, Field::Title).is_none(),
        "a real Title is never replaced"
    );
    assert_eq!(field(a, Field::Genre).suggested, ["Electronic", "Rock"]);
    assert_eq!(field(a, Field::Genre).source, Source::Discogs);
    assert_eq!(field(a, Field::Style).suggested, ["Alternative Rock"]);
    let cover = field(a, Field::Cover);
    assert_eq!(cover.source, Source::CoverArtArchive);
    assert_eq!(cover.media_type.as_deref(), Some("image/png"));
    assert!(field(a, Field::AlbumArtist).confidence >= matching::THRESHOLD);

    // The cover is kept on this device, checked as a cover.
    let sha = suggestion_cover(&f.library, cover.id).unwrap().unwrap();
    assert_eq!(lookup.cache().cover(&sha), Some(png()));
    // Nothing was written to the Songs.
    let title: Option<String> = f
        .conn()
        .query_row(
            "SELECT title FROM song WHERE id = ?1",
            [b.0.as_bytes()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(title, None);
}

#[test]
fn low_confidence_matches_are_not_offered() {
    let f = fixture();
    // Same Album and Artist, but the tracks are other songs of other lengths.
    let song = f.add(Song {
        path: "OK Computer/x.mp3",
        tags: &[
            ("TITLE", "Karma Police"),
            ("ARTIST", "Radiohead"),
            ("ALBUM", "OK Computer"),
        ],
        track: Some(6),
        length_ms: 264_000,
    });
    let mock = Mock::start(services);
    let lookup = f.lookup(&mock);

    let found = f.run(&lookup, Some(TOKEN)).unwrap();

    assert_eq!(found[0].outcome, Outcome::LowConfidence);
    assert!(f.all().is_empty());
    assert!(of(&f.all(), song, Field::Date).is_none());
}

#[test]
fn a_length_far_off_is_no_match() {
    let release = matching::Release {
        id: "r".into(),
        title: "A".into(),
        artist: "B".into(),
        year: None,
        tracks: vec![matching::Track {
            title: "Song".into(),
            artist: None,
            length_ms: Some(200_000),
            number: Some(1),
            disc: 1,
        }],
        discs: 1,
        genres: Vec::new(),
        styles: Vec::new(),
        cover_url: None,
    };
    let song = |length| LocalTrack {
        title: Some("Song".into()),
        length_ms: Some(length),
        number: Some(1),
        disc: None,
    };
    let near = matching::match_release(Some("A"), "B", &[song(202_500)], &release);
    assert!(near.confidence >= matching::THRESHOLD);
    let far = matching::match_release(Some("A"), "B", &[song(260_000)], &release);
    assert!(far.confidence < matching::THRESHOLD);
    assert_eq!(tolerance_ms(100_000), 3_000);
    assert_eq!(tolerance_ms(600_000), 12_000);
    assert_eq!(similarity("AC/DC", "ac dc"), 1.0);
    assert_eq!(similarity("Beyoncé & Jay-Z", "beyonce and jay z"), 1.0);
}

#[test]
fn accepting_gives_the_tag_editor_a_patch_and_writes_nothing() {
    let f = fixture();
    let (a, b) = f.ok_computer();
    let mock = Mock::start(services);
    let lookup = f.lookup(&mock);
    f.run(&lookup, None).unwrap();
    let all = f.all();
    let ids: Vec<i64> = [
        of(&all, b, Field::Title).unwrap().id,
        of(&all, b, Field::Date).unwrap().id,
        of(&all, a, Field::Cover).unwrap().id,
    ]
    .to_vec();

    let accepted = accept(&f.library, &ids).unwrap();

    let for_b = accepted.iter().find(|x| x.song == b).unwrap();
    assert_eq!(
        for_b.changes,
        vec![
            FieldChange::Set {
                field: "TITLE".into(),
                values: vec!["Paranoid Android".into()],
                shown: Some(Vec::new()),
            },
            FieldChange::Set {
                field: "DATE".into(),
                values: vec!["1997".into()],
                shown: Some(Vec::new()),
            },
        ]
    );
    let for_a = accepted.iter().find(|x| x.song == a).unwrap();
    assert!(for_a.changes.is_empty());
    assert_eq!(
        lookup.cache().cover(for_a.cover.as_ref().unwrap()),
        Some(png())
    );
    // Still on offer until the files change.
    assert_eq!(f.all().len(), all.len());
}

#[test]
fn dismissed_suggestions_are_not_offered_again() {
    let f = fixture();
    let (a, _) = f.ok_computer();
    let mock = Mock::start(services);
    let lookup = f.lookup(&mock);
    f.run(&lookup, None).unwrap();
    let date = of(&f.all(), a, Field::Date).unwrap();

    assert_eq!(dismiss(&f.library, &[date.id]).unwrap(), 1);
    assert!(of(&f.all(), a, Field::Date).is_none());

    // Looked up again (its file changed), the same value stays dismissed.
    f.conn()
        .execute("UPDATE song SET mtime = 2 WHERE id = ?1", [a.0.as_bytes()])
        .unwrap();
    f.run(&lookup, None).unwrap();
    assert!(of(&f.all(), a, Field::Date).is_none());
    assert!(of(&f.all(), a, Field::AlbumArtist).is_some());
}

#[test]
fn a_song_whose_file_changed_is_looked_up_again_and_hides_its_suggestions_until_then() {
    let f = fixture();
    let (a, b) = f.ok_computer();
    let mock = Mock::start(services);
    let lookup = f.lookup(&mock);
    f.run(&lookup, None).unwrap();
    assert!(
        next_group(&f.library).unwrap().is_none(),
        "everything is looked up"
    );
    assert!(of(&f.all(), b, Field::Title).is_some());

    // The tag editor (or another app) wrote the file.
    f.conn()
        .execute("UPDATE song SET mtime = 99 WHERE id = ?1", [b.0.as_bytes()])
        .unwrap();

    assert!(
        of(&f.all(), b, Field::Title).is_none(),
        "hidden until looked up again"
    );
    assert!(
        of(&f.all(), a, Field::Date).is_some(),
        "other Songs keep theirs"
    );
    let group = next_group(&f.library).unwrap().unwrap();
    assert!(group.songs.iter().any(|s| s.id == b));
    assert_eq!(progress(&f.library).unwrap().due, 1);
}

// ---- Cache, rate limits, offline --------------------------------------------------------

#[test]
fn answers_are_cached_so_nothing_is_asked_twice() {
    let f = fixture();
    let (a, _) = f.ok_computer();
    let mock = Mock::start(services);
    let lookup = f.lookup(&mock);
    f.run(&lookup, Some(TOKEN)).unwrap();
    let first = mock.seen().len();
    assert!(first > 0);
    mock.clear();

    // Looked up again (the file changed), with a fresh cache handle.
    f.conn()
        .execute("UPDATE song SET mtime = 5 WHERE id = ?1", [a.0.as_bytes()])
        .unwrap();
    let again = f.lookup(&mock);
    f.run(&again, Some(TOKEN)).unwrap();

    assert!(mock.seen().is_empty(), "{:?}", mock.seen());
    assert!(of(&f.all(), a, Field::Genre).is_some());
}

#[test]
fn not_found_is_cached_too() {
    let f = fixture();
    f.add(Song {
        path: "u.mp3",
        tags: &[
            ("TITLE", "Unknown"),
            ("ARTIST", "Nobody"),
            ("ALBUM", "Nothing"),
        ],
        track: Some(1),
        length_ms: 100_000,
    });
    let mock = Mock::start(|path, _| match path {
        "/mb/ws/2/release" => json(serde_json::json!({"releases": []})),
        _ => None,
    });
    let lookup = f.lookup(&mock);
    let mut group = next_group(&f.library).unwrap().unwrap();
    group.check_covers();

    let found = lookup.look_up(&group, None).unwrap();
    assert_eq!(found[0].outcome, Outcome::NotFound);
    assert_eq!(mock.seen().len(), 1);
    lookup.look_up(&group, None).unwrap();
    assert_eq!(mock.seen().len(), 1, "asked once");
}

#[test]
fn keeps_each_services_rate_limit() {
    assert_eq!(MUSICBRAINZ_INTERVAL, Duration::from_secs(1));
    // 60 a minute.
    assert!(DISCOGS_INTERVAL >= Duration::from_secs(1));

    let limiter = limit::RateLimiter::new(Duration::from_millis(60));
    let start = Instant::now();
    for _ in 0..4 {
        limiter.wait();
    }
    assert!(start.elapsed() >= Duration::from_millis(180));

    // Requests through a Lookup are spaced by the service's interval.
    let f = fixture();
    f.ok_computer();
    let mock = Mock::start(services);
    let lookup = Lookup::with_intervals(
        Arc::new(UreqHttp::without_proxy()),
        mock.endpoints(),
        LookupCache::open(&f.cache_dir).unwrap(),
        [Duration::from_millis(100); 3],
    );
    let start = Instant::now();
    f.run(&lookup, None).unwrap();
    // Two MusicBrainz requests (search, release) one interval apart.
    assert!(start.elapsed() >= Duration::from_millis(100));
}

/// A network that is never there.
struct Offline;

impl http::Http for Offline {
    fn get(&self, _: &str, _: &[(&str, &str)]) -> Result<HttpResponse, http::NetError> {
        Err(http::NetError::Unreachable("offline".into()))
    }
    fn post_form(&self, _: &str, _: &str) -> Result<HttpResponse, NetError> {
        unreachable!("lookup never posts")
    }
}

#[test]
fn offline_records_nothing_and_resumes_later() {
    let f = fixture();
    f.ok_computer();
    let offline = Lookup::with_intervals(
        Arc::new(Offline),
        Endpoints::default(),
        LookupCache::open(&f.cache_dir).unwrap(),
        [Duration::ZERO; 3],
    );
    let mut group = next_group(&f.library).unwrap().unwrap();
    group.check_covers();

    assert!(matches!(
        offline.look_up(&group, None),
        Err(LookupError::Offline(_))
    ));
    // Nothing recorded: the same group is due again, and nothing was cached.
    let again = next_group(&f.library).unwrap().unwrap();
    let ids = |g: &Group| g.songs.iter().map(|s| s.id).collect::<Vec<_>>();
    assert_eq!(ids(&again), ids(&group));

    // Back online, it carries on.
    let mock = Mock::start(services);
    let online = f.lookup(&mock);
    f.run(&online, None).unwrap();
    assert!(!f.all().is_empty());
}

#[test]
fn a_service_asking_to_slow_down_is_obeyed() {
    let f = fixture();
    f.ok_computer();
    let mock =
        Mock::start(|_, _| Some((503, vec![("Retry-After".into(), "7".into())], Vec::new())));
    let lookup = f.lookup(&mock);
    let group = next_group(&f.library).unwrap().unwrap();

    match lookup.look_up(&group, None) {
        Err(LookupError::Busy(pause)) => assert_eq!(pause, Duration::from_secs(7)),
        other => panic!("{other:?}"),
    }
}

// ---- Discogs ------------------------------------------------------------------------------

#[test]
fn discogs_is_asked_only_with_a_token() {
    let f = fixture();
    let (a, _) = f.ok_computer();
    let mock = Mock::start(services);
    let lookup = f.lookup(&mock);

    let found = f.run(&lookup, None).unwrap();

    assert!(
        mock.seen()
            .iter()
            .all(|r| !r.path().starts_with("/discogs"))
    );
    assert!(
        found.iter().all(|o| o.needs_discogs),
        "Genre is still missing"
    );
    assert!(of(&f.all(), a, Field::Genre).is_none());

    // A token is set: those Songs are looked up again, Discogs included.
    assert_eq!(forget_checked_without_discogs(&f.library).unwrap(), 2);
    mock.clear();
    f.run(&lookup, Some(TOKEN)).unwrap();
    assert!(mock.seen().iter().any(|r| r.path().starts_with("/discogs")));
    assert!(
        mock.seen().iter().all(|r| !r.path().starts_with("/mb")),
        "MusicBrainz from the cache"
    );
    assert_eq!(
        of(&f.all(), a, Field::Genre).unwrap().suggested,
        ["Electronic", "Rock"]
    );
}

#[test]
fn a_refused_token_is_reported_not_recorded() {
    let f = fixture();
    f.ok_computer();
    let mock = Mock::start(|path, host| {
        if path.starts_with("/discogs") {
            Some((401, Vec::new(), b"{}".to_vec()))
        } else {
            services(path, host)
        }
    });
    let lookup = f.lookup(&mock);
    let group = next_group(&f.library).unwrap().unwrap();
    assert!(matches!(
        lookup.look_up(&group, Some(TOKEN)),
        Err(LookupError::DiscogsRefused)
    ));
}

// ---- Settings -------------------------------------------------------------------------------

#[test]
fn settings_are_off_by_default_and_kept_per_device() {
    let f = fixture();
    let settings = LookupSettings::load(&f.app).unwrap();
    assert!(!settings.enabled);
    assert_eq!(settings.discogs_token(), None);

    let on = LookupSettings {
        enabled: true,
        discogs_token: Some(format!("  {TOKEN} ")),
    };
    on.save(&f.app).unwrap();
    let loaded = LookupSettings::load(&f.app).unwrap();
    assert_eq!(loaded.discogs_token(), Some(TOKEN));
    // Never shown in logs.
    assert!(!format!("{loaded:?}").contains(TOKEN));
    // In device.json, never in the Library Database.
    let device = std::fs::read_to_string(f.app.dir().join("device.json")).unwrap();
    assert!(device.contains(TOKEN));
    let in_library: i64 = f
        .conn()
        .query_row(
            "SELECT count(*) FROM library_setting WHERE value LIKE ?1",
            [format!("%{TOKEN}%")],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(in_library, 0);
}
