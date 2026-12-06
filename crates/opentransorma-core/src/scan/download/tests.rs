//! Download & read, with cloud-only files simulated as the scan's tests do: real local
//! files the Library records as cloud-only (`is_cloud_only = 1`, Tags `pending`), and
//! fake readers for what a provider can do (refuse, fail). Real OneDrive and iCloud
//! placeholders are a manual check (docs/spec/scanning.md, "Download & read").

use std::any::Any;
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

use rusqlite::OptionalExtension;
use uuid::Uuid;

use super::*;
use crate::app_data::AppData;
use crate::housekeeping::{self, ItemKind, Show};
use crate::library::Opened;
use crate::scan::cloud::{downloads_allowed_here, forbid_downloads_on_this_thread};
use crate::scan::scan;
use crate::tags::tests::{flac_with_serato, tone};

struct Fixture {
    dir: tempfile::TempDir,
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
        dir,
    }
}

impl Fixture {
    /// Scans, then records `cloud` as cloud-only files whose Tags no device has read,
    /// and reads the local ones' Tags.
    fn scan_with_cloud_only(&mut self, cloud: &[&str]) {
        scan(&mut self.library, self.device).unwrap();
        for rel_path in cloud {
            self.library
                .conn()
                .execute(
                    "UPDATE song SET is_cloud_only = 1 WHERE rel_path = ?1",
                    [rel_path],
                )
                .unwrap();
        }
        crate::scan::read_tags(&self.library, |_| {}).unwrap();
    }

    fn id(&self, rel_path: &str) -> SongId {
        let id: Vec<u8> = self
            .library
            .conn()
            .query_row("SELECT id FROM song WHERE rel_path = ?1", [rel_path], |r| {
                r.get(0)
            })
            .unwrap();
        SongId(Uuid::from_slice(&id).unwrap())
    }

    fn ids(&self, rel_paths: &[&str]) -> Vec<SongId> {
        rel_paths.iter().map(|p| self.id(p)).collect()
    }

    fn song(&self, rel_path: &str, column: &str) -> Option<String> {
        self.library
            .conn()
            .query_row(
                &format!("SELECT CAST({column} AS TEXT) FROM song WHERE rel_path = ?1"),
                [rel_path],
                |r| r.get(0),
            )
            .optional()
            .unwrap()
            .flatten()
    }

    fn not_read_yet(&self) -> Vec<String> {
        housekeeping::items(&self.library, ItemKind::NotReadYet, Show::Active, 0, 100)
            .unwrap()
            .items
            .into_iter()
            .map(|i| i.subject)
            .collect()
    }

    fn download(&self, rel_paths: &[&str], reader: &dyn FileReader) -> DownloadProgress {
        let plan = plan_download(&self.library, &self.ids(rel_paths)).unwrap();
        plan.run_with(&self.library, reader, &AtomicBool::new(false), |_| {})
            .unwrap()
    }
}

/// A fake provider: what it gives for each file name, and whether each read was on a
/// thread that may download.
#[derive(Default)]
struct Provider {
    refuse: Vec<&'static str>,
    fail: Vec<&'static str>,
    reads: Mutex<Vec<(String, bool)>>,
}

impl FileReader for Provider {
    fn forbid_downloads(&self) -> io::Result<Box<dyn Any>> {
        Ok(Box::new(()))
    }

    fn read(&self, path: &Path) -> Outcome {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        self.reads
            .lock()
            .unwrap()
            .push((name.clone(), downloads_allowed_here()));
        if self.refuse.contains(&name.as_str()) {
            Outcome::Deferred
        } else if self.fail.contains(&name.as_str()) {
            Outcome::Failed(io::Error::other("The network connection was lost"))
        } else {
            LocalFiles.read(path)
        }
    }
}

#[test]
fn a_read_song_leaves_not_read_yet_and_joins_every_view() {
    let mut f = fixture();
    flac_with_serato(&f.music, "Both/a.flac");
    tone("tone.flac", &f.music, "b.flac");
    f.scan_with_cloud_only(&["Both/a.flac", "b.flac"]);
    let a = f.id("Both/a.flac");
    assert!(crate::browse::artist(&f.library, "One").unwrap().is_none());
    assert_eq!(f.not_read_yet().len(), 2);

    let plan = plan_download(&f.library, &[a]).unwrap();
    let job = &plan.jobs[0];
    let report = record_download(&f.library, job, job.read()).unwrap();

    assert_eq!(report.result, DownloadResult::Read);
    assert_eq!(f.song("Both/a.flac", "tags_state").as_deref(), Some("read"));
    assert_eq!(f.song("Both/a.flac", "is_cloud_only").as_deref(), Some("0"));
    assert_eq!(
        f.song("Both/a.flac", "title").as_deref(),
        Some("Flac Title")
    );
    assert_eq!(
        f.song("Both/a.flac", "audio_key IS NOT NULL").as_deref(),
        Some("1")
    );
    // Facets and Album, the search index and the Recording, as a scan's read gives.
    assert!(crate::browse::artist(&f.library, "One").unwrap().is_some());
    let found = crate::search::search(&f.library, "flac title", 10).unwrap();
    assert_eq!(found.songs, [a]);
    assert!(f.song("Both/a.flac", "recording_id").is_some());

    assert_eq!(f.not_read_yet(), [f.id("b.flac").0.to_string()]);
    assert_eq!(f.song("b.flac", "tags_state").as_deref(), Some("pending"));
}

#[test]
fn the_plan_holds_only_not_read_yet_songs_with_their_total_size() {
    let mut f = fixture();
    tone("tone.flac", &f.music, "z.flac");
    tone("tone.flac", &f.music, "a.flac");
    tone("tone.flac", &f.music, "local.flac");
    f.scan_with_cloud_only(&["z.flac", "a.flac"]);
    let z_size: u64 = f.song("z.flac", "size").unwrap().parse().unwrap();
    let missing = SongId(Uuid::now_v7());

    let plan = plan_download(
        &f.library,
        &[
            f.id("z.flac"),
            f.id("local.flac"),
            f.id("a.flac"),
            f.id("z.flac"),
            missing,
        ],
    )
    .unwrap();

    let paths: Vec<_> = plan.jobs.iter().map(|j| j.rel_path.as_str()).collect();
    assert_eq!(paths, ["a.flac", "z.flac"]);
    assert_eq!(plan.bytes, 2 * z_size);
    assert_eq!(plan.jobs[0].path(), f.music.join("a.flac"));
}

#[test]
fn the_file_is_read_on_a_thread_that_may_download() {
    let mut f = fixture();
    tone("tone.flac", &f.music, "a.flac");
    f.scan_with_cloud_only(&["a.flac"]);
    let provider = Provider::default();
    // Even if the thread forbade downloads before (as scan threads do).
    let _forbidden = forbid_downloads_on_this_thread().unwrap();

    let progress = f.download(&["a.flac"], &provider);

    assert_eq!(progress.read, 1);
    assert_eq!(*provider.reads.lock().unwrap(), [("a.flac".into(), true)]);
    #[cfg(target_os = "macos")]
    assert!(!downloads_allowed_here());
}

#[test]
fn a_failure_doesnt_stop_the_others() {
    let mut f = fixture();
    for name in ["1.flac", "2.flac", "3.flac", "5.flac"] {
        tone("tone.flac", &f.music, name);
    }
    std::fs::write(f.music.join("4.flac"), b"not audio at all").unwrap();
    f.scan_with_cloud_only(&["1.flac", "2.flac", "3.flac", "4.flac", "5.flac"]);
    let provider = Provider {
        refuse: vec!["2.flac"],
        fail: vec!["3.flac"],
        ..Provider::default()
    };

    let progress = f.download(
        &["1.flac", "2.flac", "3.flac", "4.flac", "5.flac"],
        &provider,
    );

    assert_eq!(progress.done, 5);
    assert_eq!(progress.read, 2);
    assert_eq!(progress.unimportable, 1);
    let not_read: Vec<_> = progress
        .not_read
        .iter()
        .map(|r| (r.rel_path.as_str(), r.result.clone()))
        .collect();
    assert_eq!(
        not_read,
        [
            (
                "2.flac",
                DownloadResult::NotRead {
                    reason: NOT_DOWNLOADED.into()
                }
            ),
            (
                "3.flac",
                DownloadResult::NotRead {
                    reason: "The network connection was lost".into()
                }
            ),
        ]
    );
    // Undecodable: a Problem, as when a scan finds one.
    assert_eq!(f.song("4.flac", "status").as_deref(), Some("unimportable"));
    let unimportable =
        housekeeping::items(&f.library, ItemKind::Unimportable, Show::Active, 0, 10).unwrap();
    assert_eq!(unimportable.items[0].subject, f.id("4.flac").0.to_string());
    // Couldn't be read: still Not read yet, to try again.
    assert_eq!(
        f.not_read_yet(),
        [f.id("2.flac").0.to_string(), f.id("3.flac").0.to_string()]
    );
    assert_eq!(f.song("5.flac", "tags_state").as_deref(), Some("read"));
}

#[test]
fn cancelling_stops_before_the_next_file() {
    let mut f = fixture();
    for name in ["a.flac", "b.flac", "c.flac"] {
        tone("tone.flac", &f.music, name);
    }
    f.scan_with_cloud_only(&["a.flac", "b.flac", "c.flac"]);
    let plan = plan_download(&f.library, &f.ids(&["a.flac", "b.flac", "c.flac"])).unwrap();
    let stop = AtomicBool::new(false);
    let mut seen = Vec::new();

    let progress = plan
        .run_with(&f.library, &Provider::default(), &stop, |p| {
            seen.push(p.done);
            stop.store(true, Ordering::Relaxed);
        })
        .unwrap();

    assert_eq!(seen, [1]);
    assert!(progress.cancelled);
    assert_eq!((progress.done, progress.total), (1, 3));
    assert_eq!(f.song("a.flac", "tags_state").as_deref(), Some("read"));
    assert_eq!(f.not_read_yet().len(), 2);
}

#[test]
fn a_song_that_changed_meanwhile_stays_not_read_yet() {
    let mut f = fixture();
    tone("tone.flac", &f.music, "a.flac");
    f.scan_with_cloud_only(&["a.flac"]);
    let plan = plan_download(&f.library, &[f.id("a.flac")]).unwrap();
    let outcome = plan.jobs[0].read();
    // A rescan saw a new size meanwhile.
    f.library
        .conn()
        .execute("UPDATE song SET size = size + 1", [])
        .unwrap();

    let report = record_download(&f.library, &plan.jobs[0], outcome).unwrap();

    assert_eq!(
        report.result,
        DownloadResult::NotRead {
            reason: CHANGED.into()
        }
    );
    assert_eq!(f.song("a.flac", "tags_state").as_deref(), Some("pending"));
}

#[test]
fn a_read_only_library_is_refused() {
    let mut f = fixture();
    tone("tone.flac", &f.music, "a.flac");
    f.scan_with_cloud_only(&["a.flac"]);
    let a = f.id("a.flac");
    let plan = plan_download(&f.library, &[a]).unwrap();
    let outcome = plan.jobs[0].read();
    f.library.publish().unwrap();
    let other = AppData::at(f.dir.path().join("other")).with_device_name("Other");
    let Opened::LeaseHeld(held) = Library::open_folder(&other, &f.music).unwrap() else {
        panic!("the first device holds the lease");
    };
    let ro = held.open_read_only().unwrap();

    assert!(matches!(plan_download(&ro, &[a]), Err(ScanError::ReadOnly)));
    assert!(matches!(
        record_download(&ro, &plan.jobs[0], outcome),
        Err(ScanError::ReadOnly)
    ));
}

#[test]
fn progress_is_serialised_as_the_crate_reads_it() {
    let song = SongId(Uuid::nil());
    let mut progress = DownloadProgress {
        total: 2,
        total_bytes: 30,
        ..DownloadProgress::default()
    };
    progress.not_read.push(DownloadReport {
        song,
        rel_path: "a.flac".into(),
        result: DownloadResult::NotRead {
            reason: "offline".into(),
        },
    });

    assert_eq!(
        serde_json::to_value(&progress).unwrap(),
        serde_json::json!({
            "total": 2, "done": 0, "read": 0, "unimportable": 0,
            "notRead": [{
                "song": song.0.to_string(),
                "relPath": "a.flac",
                "result": { "type": "notRead", "reason": "offline" },
            }],
            "totalBytes": 30, "doneBytes": 0, "cancelled": false,
        })
    );
}
