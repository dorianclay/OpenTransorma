use std::path::{Path, PathBuf};
use std::time::Instant;

use opentransorma_core::app_data::AppData;
use opentransorma_core::plays::HeardPlay;

use super::*;
use crate::session::{self, Activity, LeaseChoice, LibraryStatus, SessionEvent, SharedPlays};

const FIXTURES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/opentransorma-core/tests/fixtures/audio"
);

struct Device {
    handle: LibraryHandle,
    _events: mpsc::Receiver<SessionEvent>,
}

impl Device {
    fn start(app_data: &Path) -> Self {
        let (tx, events) = mpsc::channel();
        let app = AppData::at(app_data)
            .with_device_name(app_data.file_name().unwrap().to_string_lossy().into_owned());
        Self {
            handle: session::start(app, tx, SharedPlays::default()),
            _events: events,
        }
    }

    fn wait_for(&self, what: &str, want: impl Fn(&LibraryStatus) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !want(&self.handle.status()) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn open_idle(&self, root: &Path) {
        self.handle.open_folder(root.to_owned()).unwrap();
        self.wait_for("an idle open Library", |s| {
            matches!(
                s,
                LibraryStatus::Open {
                    activity: Activity::Idle,
                    ..
                }
            )
        });
    }

    /// A Play, so the working copy has unpublished changes.
    fn record_play(&self, root: &Path) {
        let heard = HeardPlay {
            path: root.canonicalize().unwrap().join("tone.wav"),
            started_at: 1_700_000_000_000,
            tz_offset_min: 0,
            played_ms: 500,
            duration_ms: Some(500),
        };
        self.handle
            .send(move |s| s.record_play(&heard, None))
            .unwrap();
    }

    fn unpublished(&self) -> bool {
        self.handle
            .with_library(|l| Ok(l.has_unpublished_changes()))
            .unwrap()
    }
}

fn music(dir: &Path) -> PathBuf {
    let root = dir.join("Music");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::copy(Path::new(FIXTURES).join("tone.wav"), root.join("tone.wav")).unwrap();
    root
}

#[test]
fn with_nothing_open_there_is_nothing_to_publish() {
    let dir = tempfile::tempdir().unwrap();
    let device = Device::start(&dir.path().join("app-data"));
    assert!(matches!(
        before_sleep(&device.handle, WAIT),
        BeforeSleep::NothingToPublish
    ));
}

#[test]
fn unpublished_changes_are_published_before_sleep() {
    let dir = tempfile::tempdir().unwrap();
    let root = music(dir.path());
    let device = Device::start(&dir.path().join("app-data"));
    device.open_idle(&root);
    device.record_play(&root);
    assert!(device.unpublished());

    let outcome = before_sleep(&device.handle, WAIT);

    assert!(
        matches!(outcome, BeforeSleep::Ran(PublishOutcome::Published { .. })),
        "{outcome:?}"
    );
}

#[test]
fn a_read_only_library_is_not_published() {
    let dir = tempfile::tempdir().unwrap();
    let root = music(dir.path());
    let first = Device::start(&dir.path().join("first-mac"));
    first.open_idle(&root);
    let second = Device::start(&dir.path().join("second-mac"));
    second.handle.open_folder(root.clone()).unwrap();
    second.wait_for("the lease prompt", |s| {
        matches!(s, LibraryStatus::LeaseHeld { .. })
    });
    second
        .handle
        .answer_lease(LeaseChoice::OpenReadOnly)
        .unwrap();
    second.wait_for("read-only", |s| {
        matches!(
            s,
            LibraryStatus::Open {
                read_only: Some(_),
                ..
            }
        )
    });
    let snapshot = root.join(".opentransorma/library.db");
    let before = std::fs::metadata(&snapshot).unwrap().modified().unwrap();

    assert!(matches!(
        before_sleep(&second.handle, WAIT),
        BeforeSleep::NothingToPublish
    ));
    let after = std::fs::metadata(&snapshot).unwrap().modified().unwrap();
    assert_eq!(before, after, "the Snapshot is untouched");
}

#[test]
fn a_busy_library_thread_does_not_hold_sleep_past_the_wait() {
    let dir = tempfile::tempdir().unwrap();
    let device = Device::start(&dir.path().join("app-data"));
    let (release, held) = mpsc::channel::<()>();
    device
        .handle
        .send(move |_| {
            let _ = held.recv();
        })
        .unwrap();

    let started = Instant::now();
    let outcome = before_sleep(&device.handle, Duration::from_millis(50));

    assert!(matches!(outcome, BeforeSleep::TimedOut), "{outcome:?}");
    assert!(started.elapsed() < Duration::from_secs(5));
    drop(release);
}

#[test]
fn a_stopped_library_thread_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let device = Device::start(&dir.path().join("app-data"));
    device.handle.shutdown();
    assert!(matches!(
        before_sleep(&device.handle, WAIT),
        BeforeSleep::Gone
    ));
}
