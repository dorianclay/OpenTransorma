use std::path::Path;
use std::time::Duration;

use super::*;

const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/opentransorma-core/tests/fixtures/audio"
);
const WAIT: Duration = Duration::from_secs(30);

struct Device {
    handle: LibraryHandle,
    events: mpsc::Receiver<SessionEvent>,
    plays: SharedPlays,
}

impl Device {
    fn start(app_data: &Path) -> Self {
        let (tx, events) = mpsc::channel();
        let app = AppData::at(app_data)
            .with_device_name(app_data.file_name().unwrap().to_string_lossy().into_owned());
        let plays = SharedPlays::default();
        Self {
            handle: start(app, tx, Arc::clone(&plays)),
            events,
            plays,
        }
    }

    /// Waits for a status matching `want`, failing on timeout.
    fn wait_for(&self, what: &str, want: impl Fn(&LibraryStatus) -> bool) -> LibraryStatus {
        let deadline = Instant::now() + WAIT;
        loop {
            let status = self.handle.status();
            if want(&status) {
                return status;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                panic!("timed out waiting for {what}; status is {status:?}");
            }
            // Any event may change the status; poll again after each.
            let _ = self
                .events
                .recv_timeout(left.min(Duration::from_millis(50)));
        }
    }

    fn wait_until_idle(&self) -> LibraryStatus {
        self.wait_for("an idle open Library", |s| {
            matches!(
                s,
                LibraryStatus::Open {
                    activity: Activity::Idle,
                    ..
                }
            )
        })
    }
}

/// A Root Folder of generated tones, in two folders.
fn music(dir: &Path) -> PathBuf {
    let root = dir.join("Music");
    std::fs::create_dir_all(root.join("Album")).unwrap();
    for (from, to) in [
        ("tone.flac", "Album/01 tone.flac"),
        ("tone.mp3", "Album/02 tone.mp3"),
        ("tone.wav", "loose.wav"),
    ] {
        std::fs::copy(Path::new(FIXTURES).join(from), root.join(to)).unwrap();
    }
    root
}

#[test]
fn choosing_a_folder_creates_a_library_scans_it_and_reads_tags() {
    let dir = tempfile::tempdir().unwrap();
    let root = music(dir.path());
    let device = Device::start(&dir.path().join("app-data"));
    device.handle.open_last().unwrap();
    device.wait_for("no Library", |s| *s == LibraryStatus::NoLibrary);

    device.handle.open_folder(root.clone()).unwrap();
    let status = device.wait_until_idle();

    let LibraryStatus::Open {
        read_only,
        divergence,
        ..
    } = status
    else {
        unreachable!()
    };
    assert_eq!((read_only, divergence), (None, None));
    let listing = device.handle.folder_listing(String::new()).unwrap();
    assert_eq!(listing.root_name, "Music");
    assert_eq!(listing.count, 3);
    assert_eq!(
        listing.subfolders,
        [opentransorma_core::library::songs::Subfolder {
            name: "Album".into(),
            songs: 2
        }]
    );
    assert_eq!(listing.files, 1);
    let loose = device.handle.folder_page(String::new(), 0, 10).unwrap();
    assert_eq!(loose.len(), 1);
    assert_eq!(loose[0].rel_path, "loose.wav");
    let rows = device.handle.folder_page("Album".into(), 0, 10).unwrap();
    let paths: Vec<_> = rows.iter().map(|r| r.rel_path.as_str()).collect();
    assert_eq!(paths, ["Album/01 tone.flac", "Album/02 tone.mp3"]);
    let position = device.handle.file_position(rows[1].id).unwrap().unwrap();
    assert_eq!((position.folder.as_str(), position.index), ("Album", 1));
    assert!(rows.iter().all(|r| r.tags_state == "read"), "{rows:?}");
    assert!(rows.iter().all(|r| r.duration_ms.is_some()));

    // Tag progress was reported, ending finished.
    let progress: Vec<_> = device
        .events
        .try_iter()
        .filter_map(|e| match e {
            SessionEvent::TagProgress(p) => Some(p),
            _ => None,
        })
        .collect();
    if let Some(last) = progress.last() {
        assert!(last.is_finished());
    }

    // The Queue finds each Song's file in the Root Folder.
    let (path, location) = device.handle.locate(rows[0].id).unwrap();
    assert_eq!(
        path,
        root.canonicalize()
            .unwrap()
            .join("Album")
            .join("01 tone.flac")
    );
    assert!(!location.cloud_only);
    let queued = device.handle.folder_songs("Album".into()).unwrap();
    assert_eq!(queued.len(), 2);
    assert_eq!(queued[0].song, rows[0].id);
}

#[test]
fn quitting_publishes_and_releases_the_lease_and_restarting_reopens_without_rescanning() {
    let dir = tempfile::tempdir().unwrap();
    let root = music(dir.path());
    let app_data = dir.path().join("app-data");
    let device = Device::start(&app_data);
    device.handle.open_folder(root.clone()).unwrap();
    device.wait_until_idle();
    let first = every_song(&device, 10);

    device.handle.shutdown();

    let folder = root.join(".opentransorma");
    assert!(
        folder.join("library.db").exists(),
        "the Snapshot is published"
    );
    assert!(!folder.join("lock.json").exists(), "the lease is released");
    let known = AppData::at(&app_data).libraries().unwrap();
    assert_eq!(known.len(), 1, "remembered in libraries.json");

    let device = Device::start(&app_data);
    device.handle.open_last().unwrap();
    device.wait_until_idle();
    let again = every_song(&device, 10);
    assert_eq!(again, first, "same Songs, Tags kept, nothing read again");
}

#[test]
fn a_second_device_is_asked_and_can_open_read_only_or_take_over() {
    let dir = tempfile::tempdir().unwrap();
    let root = music(dir.path());
    let first = Device::start(&dir.path().join("first-mac"));
    first.handle.open_folder(root.clone()).unwrap();
    first.wait_until_idle();
    // After the first scan the Library is published, so its lease is in the Root Folder.
    assert!(root.join(".opentransorma/lock.json").exists());

    let second = Device::start(&dir.path().join("second-mac"));
    second.handle.open_folder(root.clone()).unwrap();
    let status = second.wait_for("the lease prompt", |s| {
        matches!(s, LibraryStatus::LeaseHeld { .. })
    });
    let LibraryStatus::LeaseHeld {
        device_name,
        waiting,
        ..
    } = status
    else {
        unreachable!()
    };
    assert_eq!(device_name, "first-mac");
    assert!(!waiting);

    second.handle.answer_lease(LeaseChoice::Wait).unwrap();
    second.wait_for("waiting", |s| {
        matches!(s, LibraryStatus::LeaseHeld { waiting: true, .. })
    });

    second
        .handle
        .answer_lease(LeaseChoice::OpenReadOnly)
        .unwrap();
    let status = second.wait_for("read-only", |s| matches!(s, LibraryStatus::Open { .. }));
    let LibraryStatus::Open { read_only, .. } = status else {
        unreachable!()
    };
    assert_eq!(
        read_only,
        Some(ReadOnlyView::OpenElsewhere {
            device_name: "first-mac".into()
        })
    );
    assert_eq!(
        second.handle.folder_listing(String::new()).unwrap().count,
        3
    );

    // Take over instead.
    second.handle.open_folder(root.clone()).unwrap();
    second.wait_for("the lease prompt again", |s| {
        matches!(s, LibraryStatus::LeaseHeld { .. })
    });
    second.handle.answer_lease(LeaseChoice::TakeOver).unwrap();
    let status = second.wait_until_idle();
    assert!(matches!(
        status,
        LibraryStatus::Open {
            read_only: None,
            ..
        }
    ));
}

#[test]
fn a_folder_that_cannot_be_opened_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let device = Device::start(&dir.path().join("app-data"));
    device
        .handle
        .open_folder(dir.path().join("no such folder"))
        .unwrap();
    device.wait_for("a failure", |s| matches!(s, LibraryStatus::Failed { .. }));
    assert!(matches!(
        device.handle.folder_listing(String::new()),
        Err(SessionError::NoLibrary)
    ));
}

#[test]
fn status_serialises_for_the_ui() {
    let status = LibraryStatus::Open {
        library_id: LibraryId::new(),
        root_folder: "/m".into(),
        read_only: Some(ReadOnlyView::NewerSchema { found: 9 }),
        divergence: None,
        activity: Activity::ReadingTags {
            progress: TagProgress {
                total: 2,
                done: 1,
                ..TagProgress::default()
            },
        },
    };
    let json = serde_json::to_value(&status).unwrap();
    assert_eq!(json["state"], "open");
    assert_eq!(json["readOnly"]["reason"], "newerSchema");
    assert_eq!(json["activity"]["kind"], "readingTags");
    assert_eq!(json["activity"]["progress"]["done"], 1);
}

#[test]
fn the_song_playing_when_the_library_closes_still_counts_as_a_play() {
    use opentransorma_core::playback::{PlayState, PlayerEvent, PlayerStatus};
    use opentransorma_core::plays::Moment;

    let dir = tempfile::tempdir().unwrap();
    let root = music(dir.path());
    let app_data = dir.path().join("app-data");
    let device = Device::start(&app_data);
    device.handle.open_folder(root.clone()).unwrap();
    device.wait_until_idle();
    let path = root.canonicalize().unwrap().join("loose.wav");

    // Five minutes of a ten-minute Song heard, still playing when the app quits.
    {
        let mut tracker = device.plays.lock().unwrap();
        let start = Moment::now();
        let status = |position_ms| PlayerStatus {
            state: PlayState::Playing,
            path: Some(path.clone()),
            position_ms,
            duration_ms: Some(600_000),
            volume: 1.0,
            output_device: None,
        };
        tracker.on_event(&PlayerEvent::Started { path: path.clone() }, start);
        for s in 1..=600u64 {
            let at = start.after_ms(s * 500);
            assert_eq!(tracker.tick(&status(s * 500), at), None);
        }
    }
    device.handle.shutdown();

    let device = Device::start(&app_data);
    device.handle.open_last().unwrap();
    device.wait_until_idle();
    let history = device
        .handle
        .with_library(|l| Ok(l.listening_history(10)?))
        .unwrap();
    assert_eq!(history.len(), 1, "{history:?}");
    assert_eq!(history[0].played_ms, 300_000);
}

/// Up to `limit` of the Library's Songs, subfolders included, by path.
fn every_song(device: &Device, limit: usize) -> Vec<SongRow> {
    device
        .handle
        .with_library(move |l| Ok(songs::list_songs(l, "", 0, limit)?))
        .unwrap()
}

/// Polls the Root Folder's Songs until `want` holds, failing on timeout.
fn wait_for_songs(device: &Device, what: &str, want: impl Fn(&[SongRow]) -> bool) -> Vec<SongRow> {
    let deadline = Instant::now() + WAIT;
    loop {
        let rows = every_song(device, 100);
        if want(&rows) {
            return rows;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {rows:?}"
        );
        let _ = device.events.recv_timeout(Duration::from_millis(100));
    }
}

#[test]
fn files_changed_while_open_are_picked_up_within_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let root = music(dir.path());
    let device = Device::start(&dir.path().join("app-data"));
    device.handle.open_folder(root.clone()).unwrap();
    device.wait_until_idle();
    let before = every_song(&device, 10);
    let song = before[0].clone();
    assert_eq!(song.rel_path, "Album/01 tone.flac");

    // Another tool rewrites the file in place: the same Song, read again.
    let started = Instant::now();
    std::fs::copy(
        Path::new(FIXTURES).join("gapless-a.flac"),
        root.join("Album/01 tone.flac"),
    )
    .unwrap();
    let rows = wait_for_songs(&device, "the rewritten file to be read", |rows| {
        rows[0].tags_state == "read" && rows[0].duration_ms != song.duration_ms
    });
    assert_eq!(rows[0].id, song.id);
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "took {:?}",
        started.elapsed()
    );

    // A new file is found by a full scan.
    std::fs::copy(Path::new(FIXTURES).join("tone.ogg"), root.join("new.ogg")).unwrap();
    let rows = wait_for_songs(&device, "the new file", |rows| rows.len() == 4);
    assert!(rows.iter().any(|r| r.rel_path == "new.ogg"));
    device.handle.shutdown();
}
