use std::collections::HashSet;
use std::sync::atomic::AtomicUsize;
use std::thread::ThreadId;

use rusqlite::OptionalExtension;
use uuid::Uuid;

use super::*;
use crate::app_data::AppData;
use crate::scan::scan;
use crate::tags::tests::{flac_with_serato, m4a_with_serato, mp3_with_serato, tone};

struct Fixture {
    _dir: tempfile::TempDir,
    music: PathBuf,
    library: Library,
    device: Uuid,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let app = AppData::at(dir.path().join("app-data"));
    let music = dir.path().join("Music");
    std::fs::create_dir(&music).unwrap();
    let library = Library::create(&app, &music).unwrap();
    Fixture {
        music: library.root_folder().to_owned(),
        library,
        device: Uuid::now_v7(),
        _dir: dir,
    }
}

impl Fixture {
    fn scan(&mut self) {
        scan(&mut self.library, self.device).unwrap();
    }

    fn read_with(&self, reader: impl FileReader, threads: usize) -> TagProgress {
        let reading = TagReading::start_with(&self.library, Arc::new(reader), threads).unwrap();
        run(&self.library, reading, &mut |_| {}).unwrap()
    }

    fn query<T: rusqlite::types::FromSql>(&self, sql: &str, rel_path: &str) -> Option<T> {
        self.library
            .conn()
            .query_row(sql, [rel_path], |r| r.get(0))
            .optional()
            .unwrap()
    }

    fn song(&self, rel_path: &str, column: &str) -> Option<String> {
        self.query(
            &format!("SELECT CAST({column} AS TEXT) FROM song WHERE rel_path = ?1"),
            rel_path,
        )
    }

    fn tags(&self, rel_path: &str) -> Vec<(String, i64, String, bool)> {
        self.library
            .conn()
            .prepare(
                "SELECT field, ord, value, native_multi FROM tag
                 JOIN song ON song.id = tag.song_id
                 WHERE rel_path = ?1 ORDER BY field, ord",
            )
            .unwrap()
            .query_map([rel_path], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn set_cloud_only(&self, rel_path: &str) {
        self.library
            .conn()
            .execute(
                "UPDATE song SET is_cloud_only = 1 WHERE rel_path = ?1",
                [rel_path],
            )
            .unwrap();
    }
}

fn tag<'a>(tags: &'a [(String, i64, String, bool)], field: &str) -> Vec<&'a str> {
    tags.iter()
        .filter(|t| t.0 == field)
        .map(|t| t.2.as_str())
        .collect()
}

#[test]
fn records_the_audio_key_of_each_song_read() {
    let mut f = fixture();
    let mp3 = mp3_with_serato(&f.music, "a.mp3");
    tone("tone.opus", &f.music, "b.opus");
    std::fs::write(f.music.join("broken.flac"), b"not audio").unwrap();
    f.scan();

    read_tags(&f.library, |_| {}).unwrap();

    let key: Vec<u8> = f
        .query("SELECT audio_key FROM song WHERE rel_path = ?1", "a.mp3")
        .unwrap();
    assert_eq!(
        key,
        crate::audio_key::audio_key(&mp3)
            .unwrap()
            .as_bytes()
            .to_vec()
    );
    assert_eq!(f.song("a.mp3", "audio_key_version").as_deref(), Some("1"));
    assert_eq!(f.song("b.opus", "audio_key_version").as_deref(), Some("1"));
    let none: Option<Option<Vec<u8>>> = f.query(
        "SELECT audio_key FROM song WHERE rel_path = ?1",
        "broken.flac",
    );
    assert_eq!(none, Some(None));
}

#[test]
fn reads_tags_and_facet_fields_of_local_songs() {
    let mut f = fixture();
    m4a_with_serato(&f.music, "Charli xcx/Brat/03.m4a", "Club classics");
    mp3_with_serato(&f.music, "Various/a.mp3");
    flac_with_serato(&f.music, "Various/b.flac");
    f.scan();

    let progress = read_tags(&f.library, |_| {}).unwrap();

    assert_eq!(progress.total, 3);
    assert_eq!(progress.read, 3);
    assert!(progress.is_finished());
    let m4a = "Charli xcx/Brat/03.m4a";
    assert_eq!(f.song(m4a, "tags_state").as_deref(), Some("read"));
    assert_eq!(f.song(m4a, "title").as_deref(), Some("Club classics"));
    assert_eq!(f.song(m4a, "album").as_deref(), Some("Brat"));
    assert_eq!(f.song(m4a, "album_artist").as_deref(), Some("Charli xcx"));
    assert_eq!(f.song(m4a, "year").as_deref(), Some("2024"));
    assert_eq!(f.song(m4a, "track_no").as_deref(), Some("3"));
    assert_eq!(f.song(m4a, "is_compilation").as_deref(), Some("1"));
    assert_eq!(f.song(m4a, "isrc").as_deref(), Some("GBAHT2400001"));
    assert_eq!(f.song(m4a, "codec").as_deref(), Some("AAC"));
    assert!(f.song(m4a, "duration_ms").is_some());
    assert!(f.song(m4a, "sample_rate").is_some());

    // Raw values: splitting on Separators is not done here.
    let tags = f.tags(m4a);
    assert_eq!(tag(&tags, "ARTIST"), ["Charli xcx, Billie Eilish"]);
    assert_eq!(tag(&tags, "STYLE"), ["Hyperpop"]);
    assert!(tags.iter().all(|t| !t.3));

    // Native multi-values keep their order and are flagged.
    let tags = f.tags("Various/b.flac");
    assert_eq!(tag(&tags, "ARTIST"), ["One", "Two"]);
    assert!(tags.iter().filter(|t| t.0 == "ARTIST").all(|t| t.3));
    assert_eq!(
        tags.iter()
            .filter(|t| t.0 == "ARTIST")
            .map(|t| t.1)
            .collect::<Vec<_>>(),
        [0, 1]
    );
    assert_eq!(
        f.song("Various/a.mp3", "id3_version").as_deref(),
        Some("ID3v2.4")
    );
}

#[test]
fn dj_data_never_reaches_the_tag_table() {
    let mut f = fixture();
    m4a_with_serato(&f.music, "a.m4a", "A");
    mp3_with_serato(&f.music, "b.mp3");
    flac_with_serato(&f.music, "c.flac");
    f.scan();

    read_tags(&f.library, |_| {}).unwrap();

    let leaked: i64 = f
        .library
        .conn()
        .query_row(
            "SELECT count(*) FROM tag
             WHERE lower(field) LIKE '%serato%' OR lower(field) LIKE '%markers%'
                OR lower(field) LIKE '%beatgrid%' OR field = 'GEOB'
                OR value LIKE '%YXBw%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(leaked, 0);
    let total: i64 = f
        .library
        .conn()
        .query_row("SELECT count(*) FROM tag", [], |r| r.get(0))
        .unwrap();
    assert!(total > 10);
}

#[test]
fn undecodable_files_become_unimportable() {
    let mut f = fixture();
    std::fs::write(f.music.join("broken.mp3"), b"definitely not an mp3").unwrap();
    tone("tone.ogg", &f.music, "fine.ogg");
    f.scan();

    let progress = read_tags(&f.library, |_| {}).unwrap();

    assert_eq!(progress.unimportable, 1);
    assert_eq!(progress.read, 1);
    assert_eq!(
        f.song("broken.mp3", "status").as_deref(),
        Some("unimportable")
    );
    assert_eq!(f.song("fine.ogg", "status").as_deref(), Some("present"));
    assert_eq!(
        f.song("broken.mp3", "unimportable_cause").as_deref(),
        Some("not_audio")
    );
    assert_eq!(
        f.song("broken.mp3", "unimportable_detail").as_deref(),
        Some("not a recognised audio file")
    );
    assert_eq!(
        f.song("fine.ogg", "unimportable_cause IS NULL").as_deref(),
        Some("1")
    );
    // Not retried until the file changes.
    assert_eq!(read_tags(&f.library, |_| {}).unwrap().total, 0);
}

#[test]
fn an_mp3_lofty_refuses_but_the_player_plays_is_imported_with_its_tags() {
    let mut f = fixture();
    crate::tags::lenient_fixture(&f.music, "album/01.mp3");
    f.scan();

    let progress = read_tags(&f.library, |_| {}).unwrap();

    assert_eq!(progress.read, 1);
    assert_eq!(progress.unimportable, 0);
    let path = "album/01.mp3";
    assert_eq!(f.song(path, "status").as_deref(), Some("present"));
    assert_eq!(f.song(path, "title").as_deref(), Some("A Title"));
    assert_eq!(f.song(path, "codec").as_deref(), Some("MP3"));
    assert!(f.song(path, "duration_ms").is_some());
    assert_eq!(f.song(path, "audio_key IS NOT NULL").as_deref(), Some("1"));
    assert_eq!(
        f.song(path, "unimportable_cause IS NULL").as_deref(),
        Some("1")
    );
    assert_eq!(tag(&f.tags(path), "ARTIST"), ["An Artist"]);
}

/// Tags read fine but the audio doesn't decode (e.g. an unsupported codec).
struct TagsButNoAudio;

impl FileReader for TagsButNoAudio {
    fn forbid_downloads(&self) -> io::Result<Box<dyn Any>> {
        Ok(Box::new(()))
    }

    fn read(&self, path: &Path) -> Outcome {
        Outcome::Unimportable {
            reason: crate::tags::Unimportable::new(
                crate::tags::UnimportableCause::Unsupported,
                "unsupported codec",
            ),
            tags: Some(Box::new(crate::tags::read_file(path).unwrap())),
        }
    }
}

#[test]
fn unimportable_songs_keep_the_tags_that_could_be_read() {
    let mut f = fixture();
    flac_with_serato(&f.music, "a.flac");
    f.scan();

    let progress = f.read_with(TagsButNoAudio, 1);

    assert_eq!(progress.unimportable, 1);
    assert_eq!(f.song("a.flac", "status").as_deref(), Some("unimportable"));
    assert_eq!(f.song("a.flac", "title").as_deref(), Some("Flac Title"));
    assert_eq!(
        f.song("a.flac", "unimportable_cause").as_deref(),
        Some("unsupported")
    );
    assert_eq!(
        f.song("a.flac", "unimportable_detail").as_deref(),
        Some("unsupported codec")
    );
    assert_eq!(tag(&f.tags("a.flac"), "TITLE"), ["Flac Title"]);
}

#[test]
fn a_fixed_unimportable_file_is_read_after_it_changes() {
    let mut f = fixture();
    std::fs::write(f.music.join("a.flac"), b"broken").unwrap();
    f.scan();
    read_tags(&f.library, |_| {}).unwrap();

    flac_with_serato(&f.music, "a.flac");
    f.scan();
    read_tags(&f.library, |_| {}).unwrap();

    assert_eq!(f.song("a.flac", "status").as_deref(), Some("present"));
    assert_eq!(f.song("a.flac", "title").as_deref(), Some("Flac Title"));
}

#[test]
fn stale_tags_are_replaced_by_the_files_tags() {
    let mut f = fixture();
    m4a_with_serato(&f.music, "a.m4a", "Old title");
    f.scan();
    read_tags(&f.library, |_| {}).unwrap();

    m4a_with_serato(&f.music, "a.m4a", "A much newer title");
    f.scan();
    assert_eq!(f.song("a.m4a", "tags_state").as_deref(), Some("stale"));
    read_tags(&f.library, |_| {}).unwrap();

    assert_eq!(
        f.song("a.m4a", "title").as_deref(),
        Some("A much newer title")
    );
    assert_eq!(tag(&f.tags("a.m4a"), "TITLE"), ["A much newer title"]);
}

/// A fake reader that records which threads forbade downloads and what was read.
#[derive(Default)]
struct Recorder {
    forbidden_on: Mutex<HashSet<ThreadId>>,
    read: Mutex<Vec<PathBuf>>,
    read_while_allowed: AtomicUsize,
    fail_to_forbid: bool,
    outcome: Option<fn() -> Outcome>,
}

impl FileReader for Arc<Recorder> {
    fn forbid_downloads(&self) -> io::Result<Box<dyn Any>> {
        if self.fail_to_forbid {
            return Err(io::Error::other("no policy"));
        }
        self.forbidden_on
            .lock()
            .unwrap()
            .insert(std::thread::current().id());
        Ok(Box::new(()))
    }

    fn read(&self, path: &Path) -> Outcome {
        if !self
            .forbidden_on
            .lock()
            .unwrap()
            .contains(&std::thread::current().id())
        {
            self.read_while_allowed.fetch_add(1, Ordering::SeqCst);
        }
        self.read.lock().unwrap().push(path.to_owned());
        match self.outcome {
            Some(outcome) => outcome(),
            None => LocalFiles.read(path),
        }
    }
}

#[test]
fn every_worker_forbids_downloads_before_reading() {
    let mut f = fixture();
    for i in 0..20 {
        tone("tone.mp3", &f.music, &format!("{i:02}.mp3"));
    }
    f.scan();
    let recorder = Arc::new(Recorder::default());

    let progress = f.read_with(Arc::clone(&recorder), 4);

    assert_eq!(progress.read, 20);
    assert_eq!(recorder.read.lock().unwrap().len(), 20);
    assert_eq!(recorder.read_while_allowed.load(Ordering::SeqCst), 0);
    // Not on the calling thread: the workers are background threads.
    assert!(
        !recorder
            .forbidden_on
            .lock()
            .unwrap()
            .contains(&std::thread::current().id())
    );
}

#[test]
fn cloud_only_songs_are_never_opened() {
    let mut f = fixture();
    tone("tone.flac", &f.music, "local.flac");
    tone("tone.flac", &f.music, "cloud.flac");
    f.scan();
    f.set_cloud_only("cloud.flac");
    let recorder = Arc::new(Recorder::default());

    let progress = f.read_with(Arc::clone(&recorder), 2);

    assert_eq!(*recorder.read.lock().unwrap(), [f.music.join("local.flac")]);
    assert_eq!(progress.cloud_only, 1);
    assert_eq!(progress.total, 1);
    assert_eq!(
        f.song("cloud.flac", "tags_state").as_deref(),
        Some("pending")
    );
    assert_eq!(f.song("local.flac", "tags_state").as_deref(), Some("read"));
}

#[test]
fn a_refused_download_defers_the_song() {
    let mut f = fixture();
    tone("tone.flac", &f.music, "a.flac");
    f.scan();
    let recorder = Arc::new(Recorder {
        outcome: Some(|| outcome(Err(ReadError::CloudOnly))),
        ..Recorder::default()
    });

    let progress = f.read_with(recorder, 1);

    assert_eq!(progress.deferred, 1);
    assert_eq!(progress.read, 0);
    assert_eq!(f.song("a.flac", "tags_state").as_deref(), Some("pending"));
    assert_eq!(f.song("a.flac", "is_cloud_only").as_deref(), Some("1"));
    // Next time it isn't opened at all.
    let again = Arc::new(Recorder::default());
    assert_eq!(f.read_with(Arc::clone(&again), 1).cloud_only, 1);
    assert!(again.read.lock().unwrap().is_empty());
}

#[cfg(target_os = "macos")]
#[test]
fn edeadlk_from_the_os_defers_the_song() {
    let mut f = fixture();
    tone("tone.flac", &f.music, "a.flac");
    f.scan();
    let recorder = Arc::new(Recorder {
        outcome: Some(|| {
            outcome(Err(ReadError::from_io(io::Error::from_raw_os_error(
                libc::EDEADLK,
            ))))
        }),
        ..Recorder::default()
    });

    let progress = f.read_with(recorder, 1);

    assert_eq!(progress.deferred, 1);
    assert_eq!(f.song("a.flac", "tags_state").as_deref(), Some("pending"));
}

#[test]
fn nothing_is_read_if_downloads_cant_be_forbidden() {
    let mut f = fixture();
    tone("tone.flac", &f.music, "a.flac");
    f.scan();
    let recorder = Arc::new(Recorder {
        fail_to_forbid: true,
        ..Recorder::default()
    });

    let progress = f.read_with(Arc::clone(&recorder), 2);

    assert!(recorder.read.lock().unwrap().is_empty());
    assert_eq!(progress.done, 0);
    assert_eq!(f.song("a.flac", "tags_state").as_deref(), Some("pending"));
}

#[test]
fn files_that_cant_be_read_are_left_to_retry() {
    let mut f = fixture();
    tone("tone.flac", &f.music, "a.flac");
    f.scan();
    std::fs::remove_file(f.music.join("a.flac")).unwrap();

    let progress = read_tags(&f.library, |_| {}).unwrap();

    assert_eq!(progress.failed, 1);
    assert_eq!(f.song("a.flac", "tags_state").as_deref(), Some("pending"));
    assert_eq!(f.song("a.flac", "status").as_deref(), Some("present"));
}

#[test]
fn a_file_that_changed_while_being_read_is_not_overwritten() {
    let mut f = fixture();
    m4a_with_serato(&f.music, "a.m4a", "Title");
    f.scan();
    let mut reading = TagReading::start(&f.library).unwrap();
    let batch = reading.next_batch().unwrap();
    // A rescan noticed a new size meanwhile.
    f.library
        .conn()
        .execute("UPDATE song SET size = size + 1", [])
        .unwrap();

    reading.record(&f.library, batch).unwrap();

    assert_eq!(f.song("a.m4a", "tags_state").as_deref(), Some("pending"));
    assert!(f.tags("a.m4a").is_empty());
}

/// A first scan of a thousand local files completes, and the Library fills in batch
/// by batch while the workers run.
#[test]
fn a_thousand_files_are_read_progressively() {
    let mut f = fixture();
    let fixtures = [
        "tone.mp3",
        "tone-aac.m4a",
        "tone.flac",
        "tone.ogg",
        "tone.opus",
    ];
    for i in 0..1000 {
        let fixture = fixtures[i % fixtures.len()];
        let ext = Path::new(fixture).extension().unwrap().to_str().unwrap();
        tone(
            fixture,
            &f.music,
            &format!("Artist {}/Album {}/{i:04}.{ext}", i / 100, i / 10),
        );
    }
    f.scan();
    let mut updates = Vec::new();

    let progress = read_tags(&f.library, |p| {
        let visible: i64 = f
            .library
            .conn()
            .query_row(
                "SELECT count(*) FROM song WHERE tags_state = 'read'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        updates.push((p.done, visible));
    })
    .unwrap();

    assert_eq!(progress.total, 1000);
    assert_eq!(progress.read, 1000, "{progress:?}");
    assert_eq!(updates.first(), Some(&(0, 0)));
    assert_eq!(updates.last(), Some(&(1000, 1000)));
    // Results became visible in several steps, each recorded as reported.
    assert!(updates.len() >= 5, "{updates:?}");
    assert!(
        updates
            .iter()
            .all(|(done, visible)| *done as i64 == *visible)
    );
    assert!(updates.windows(2).all(|w| w[0].0 < w[1].0));
}
