//! Watching the Root Folder while the Library is open (docs/spec/scanning.md, "Staying
//! in step").
//!
//! [`RootWatcher`] reports what the OS says changed (FSEvents, ReadDirectoryChangesW,
//! inotify, through the `notify` crate). Another tool rewriting a file reports it
//! several times while it writes, so changes go through [`Settle`] first: a path is
//! handed on only once it has been quiet, with the same size and modified time, for
//! [`SETTLE_TIME`]. The caller then re-checks the settled paths with
//! [`refresh`](super::refresh) and reads the Tags that changed.
//!
//! [`Settle`] is pure (the caller passes the time and looks at files), so it is tested
//! without a clock.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use notify::event::{AccessKind, AccessMode};
use notify::{EventKind, RecursiveMode, Watcher};

use super::walk::system_time_ms;

/// How long a changed path must stay unchanged before it is read again.
pub const SETTLE_TIME: Duration = Duration::from_secs(2);

/// What the OS reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// These paths (files or folders) changed.
    Paths(Vec<PathBuf>),
    /// Events were lost or coalesced (or the watcher failed): only a full scan can tell
    /// what changed.
    Rescan,
}

/// Watches a Root Folder, recursively, until dropped.
pub struct RootWatcher {
    _watcher: notify::RecommendedWatcher,
}

impl std::fmt::Debug for RootWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RootWatcher")
    }
}

impl RootWatcher {
    /// Starts watching `root`. `on_change` is called on a thread of the watcher's own.
    pub fn start(
        root: &Path,
        mut on_change: impl FnMut(Change) + Send + 'static,
    ) -> Result<Self, notify::Error> {
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<_>| {
            if let Some(change) = change_of(event) {
                on_change(change);
            }
        })?;
        watcher.watch(root, RecursiveMode::Recursive)?;
        Ok(Self { _watcher: watcher })
    }
}

fn change_of(event: notify::Result<notify::Event>) -> Option<Change> {
    let event = match event {
        Ok(event) => event,
        Err(e) => {
            log::warn!("file watching: {e}; scanning again");
            return Some(Change::Rescan);
        }
    };
    if event.need_rescan() {
        return Some(Change::Rescan);
    }
    match event.kind {
        // Opening or reading a file changes nothing; closing it after writing does.
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => {}
        EventKind::Access(_) => return None,
        _ => {}
    }
    (!event.paths.is_empty()).then_some(Change::Paths(event.paths))
}

/// A file's size and modified time (Unix ms), by `lstat` (nothing is read, so nothing
/// is downloaded). `None` if there is nothing at `path`.
pub fn fingerprint(path: &Path) -> Option<(u64, i64)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some((meta.len(), meta.modified().map(system_time_ms).unwrap_or(0)))
}

/// Changed paths waiting to be quiet for [`SETTLE_TIME`].
#[derive(Debug, Default)]
pub struct Settle {
    paths: HashMap<PathBuf, Waiting>,
    rescan_at: Option<Instant>,
}

#[derive(Debug)]
struct Waiting {
    quiet_at: Instant,
    /// The path's [`fingerprint`] when last seen.
    seen: Option<(u64, i64)>,
}

/// What has settled.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Settled {
    pub paths: Vec<PathBuf>,
    /// A full scan is wanted.
    pub rescan: bool,
}

impl Settled {
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty() && !self.rescan
    }
}

impl Settle {
    /// Records a change reported at `now`; `look` gives a path's [`fingerprint`].
    pub fn note(
        &mut self,
        change: Change,
        now: Instant,
        mut look: impl FnMut(&Path) -> Option<(u64, i64)>,
    ) {
        match change {
            Change::Rescan => self.rescan_at = Some(now + SETTLE_TIME),
            Change::Paths(paths) => {
                for path in paths {
                    let seen = look(&path);
                    self.paths.insert(
                        path,
                        Waiting {
                            quiet_at: now + SETTLE_TIME,
                            seen,
                        },
                    );
                }
            }
        }
    }

    /// When the next path may have settled.
    pub fn next_due(&self) -> Option<Instant> {
        self.paths
            .values()
            .map(|w| w.quiet_at)
            .chain(self.rescan_at)
            .min()
    }

    /// Takes the paths that have been quiet for [`SETTLE_TIME`] by `now`. A path still
    /// changing (its fingerprint, from `look`, isn't the one last seen) waits again.
    pub fn take_due(
        &mut self,
        now: Instant,
        mut look: impl FnMut(&Path) -> Option<(u64, i64)>,
    ) -> Settled {
        let mut settled = Settled::default();
        if self.rescan_at.is_some_and(|at| at <= now) {
            self.rescan_at = None;
            settled.rescan = true;
        }
        self.paths.retain(|path, waiting| {
            if waiting.quiet_at > now {
                return true;
            }
            let seen = look(path);
            if seen != waiting.seen {
                waiting.seen = seen;
                waiting.quiet_at = now + SETTLE_TIME;
                return true;
            }
            settled.paths.push(path.clone());
            false
        });
        settled.paths.sort();
        settled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Change {
        Change::Paths(names.iter().map(PathBuf::from).collect())
    }

    #[test]
    fn a_path_settles_once_quiet_for_the_settle_time() {
        let t0 = Instant::now();
        let mut s = Settle::default();
        s.note(paths(&["/m/a.mp3"]), t0, |_| Some((1, 1)));

        assert_eq!(s.next_due(), Some(t0 + SETTLE_TIME));
        assert!(
            s.take_due(t0 + Duration::from_secs(1), |_| Some((1, 1)))
                .is_empty()
        );
        let settled = s.take_due(t0 + SETTLE_TIME, |_| Some((1, 1)));
        assert_eq!(settled.paths, [PathBuf::from("/m/a.mp3")]);
        assert_eq!(s.next_due(), None);
    }

    #[test]
    fn every_new_event_restarts_the_wait() {
        let t0 = Instant::now();
        let mut s = Settle::default();
        s.note(paths(&["/m/a.mp3"]), t0, |_| Some((1, 1)));
        s.note(paths(&["/m/a.mp3"]), t0 + Duration::from_secs(1), |_| {
            Some((2, 2))
        });

        assert!(s.take_due(t0 + SETTLE_TIME, |_| Some((2, 2))).is_empty());
        let later = t0 + Duration::from_secs(3);
        assert_eq!(s.take_due(later, |_| Some((2, 2))).paths.len(), 1);
    }

    #[test]
    fn a_file_still_growing_without_events_waits_again() {
        let t0 = Instant::now();
        let mut s = Settle::default();
        s.note(paths(&["/m/a.mp3"]), t0, |_| Some((1, 1)));

        assert!(s.take_due(t0 + SETTLE_TIME, |_| Some((5, 1))).is_empty());
        assert_eq!(s.next_due(), Some(t0 + 2 * SETTLE_TIME));
        let settled = s.take_due(t0 + 2 * SETTLE_TIME, |_| Some((5, 1)));
        assert_eq!(settled.paths.len(), 1);
    }

    #[test]
    fn a_deleted_file_settles_too() {
        let t0 = Instant::now();
        let mut s = Settle::default();
        s.note(paths(&["/m/gone.mp3"]), t0, |_| None);
        assert_eq!(s.take_due(t0 + SETTLE_TIME, |_| None).paths.len(), 1);
    }

    #[test]
    fn lost_events_ask_for_a_full_scan_once_settled() {
        let t0 = Instant::now();
        let mut s = Settle::default();
        s.note(Change::Rescan, t0, |_| None);
        assert!(!s.take_due(t0, |_| None).rescan);
        assert!(s.take_due(t0 + SETTLE_TIME, |_| None).rescan);
        assert!(!s.take_due(t0 + SETTLE_TIME, |_| None).rescan);
    }

    #[test]
    fn reading_a_file_is_not_a_change() {
        let event = notify::Event::new(EventKind::Access(AccessKind::Read)).add_path("/m/a".into());
        assert_eq!(change_of(Ok(event)), None);
        let event = notify::Event::new(EventKind::Access(AccessKind::Close(AccessMode::Write)))
            .add_path("/m/a".into());
        assert_eq!(change_of(Ok(event)), Some(paths(&["/m/a"])));
    }

    /// The real watcher, end to end: a file written in the watched folder is reported.
    #[test]
    fn reports_a_file_written_in_the_root_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _watcher = RootWatcher::start(&root, move |c| {
            let _ = tx.send(c);
        })
        .unwrap();
        // FSEvents may report events from just before the watch started; give it a
        // moment, then write.
        std::thread::sleep(Duration::from_millis(200));
        let file = root.join("Album").join("a.mp3");
        std::fs::create_dir(root.join("Album")).unwrap();
        std::fs::write(&file, b"x").unwrap();

        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left).expect("no event within 10 s") {
                Change::Paths(paths) if paths.contains(&file) => break,
                // inotify (Linux) watches a new folder only once it has seen it created,
                // so a file written into it at once may go unreported; the new folder is
                // reported, and a refresh scans fully for a folder with no Songs yet.
                Change::Paths(paths) if paths.contains(&file.parent().unwrap().to_owned()) => {
                    break;
                }
                Change::Rescan => break,
                Change::Paths(_) => {}
            }
        }
    }
}
