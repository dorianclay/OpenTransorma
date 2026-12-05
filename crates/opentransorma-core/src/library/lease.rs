//! The lease that keeps a Library open for changes on one device at a time, and the
//! OS lock that keeps it to one app instance per machine
//! (docs/spec/library-database.md, "Lease").
//!
//! The lease is `<Root Folder>/.opentransorma/lock.json`. A synced folder can't give
//! real mutual exclusion, so the lease is a warning for the normal case; Snapshot
//! generations catch the divergence it can't prevent (see [`super::snapshot`]).

use std::fs::{File, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::snapshot::replace_file;
use super::{LibraryError, LibraryId};

/// The lease file inside `.opentransorma/`.
pub const LEASE_FILE: &str = "lock.json";

/// How long a lease's `heartbeat_seq` may stay unchanged, as watched on this device's
/// monotonic clock, before the lease is called probably stale.
pub const LEASE_SECONDS: u64 = 30 * 60;

/// How often the app should call [`super::Library::heartbeat`] while a Library is open.
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// The contents of `lock.json`: who has the Library open for changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lease {
    pub library_id: LibraryId,
    pub device_id: Uuid,
    /// Shown to the user on other devices ("open on Dorian's MacBook").
    pub device_name: String,
    /// A new id each time the Library is opened.
    pub session_id: Uuid,
    /// Advanced by every heartbeat. Staleness is judged only by whether this moves.
    pub heartbeat_seq: u64,
    /// Unix milliseconds by the holder's own clock: a hint for the user, never used to
    /// decide staleness.
    pub heartbeat_at: i64,
    pub lease_seconds: u64,
    /// The Snapshot generation the holder last loaded or published.
    pub snapshot_generation: i64,
}

/// What a device waiting on another device's lease sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaseState {
    /// Nobody else holds the lease any more: [`super::LeaseHeld::retry`] will open the
    /// Library for changes.
    Free,
    /// Another device still holds it.
    Held {
        holder: Lease,
        /// How long this device has watched `heartbeat_seq` without it advancing.
        unchanged_for: Duration,
        /// `unchanged_for` is at least the lease's `lease_seconds`. Only a hint for the
        /// prompt: the app never takes over on its own.
        probably_stale: bool,
    },
}

/// Reads `lock.json`. A file that can't be parsed is reported as no lease, because a
/// lease nobody can read protects nothing; it is overwritten when the lease is taken.
pub(crate) fn read_lease(path: &Path) -> Result<Option<Lease>, LibraryError> {
    match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(lease) => Ok(Some(lease)),
            Err(e) => {
                log::warn!("ignoring unreadable lease {}: {e}", path.display());
                Ok(None)
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(LibraryError::Io {
            path: path.to_owned(),
            source,
        }),
    }
}

/// Writes `lock.json` through a temp file named for this session, so two devices'
/// temp files never collide in the synced folder.
pub(crate) fn write_lease(folder: &Path, lease: &Lease) -> Result<(), LibraryError> {
    let path = folder.join(LEASE_FILE);
    let tmp = folder.join(format!(
        "{LEASE_FILE}.tmp-{}-{}",
        lease.device_id, lease.session_id
    ));
    let io_err = |source| LibraryError::Io {
        path: path.clone(),
        source,
    };
    let mut bytes = serde_json::to_vec_pretty(lease).expect("a lease always serialises");
    bytes.push(b'\n');
    let mut file = File::create(&tmp).map_err(io_err)?;
    file.write_all(&bytes).map_err(io_err)?;
    file.sync_all().map_err(io_err)?;
    drop(file);
    replace_file(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io_err(e)
    })
}

/// Watches another device's lease on this device's monotonic clock.
#[derive(Debug)]
pub(crate) struct LeaseWatch {
    seen: (Uuid, u64),
    since: Instant,
}

impl LeaseWatch {
    pub(crate) fn new(lease: &Lease, now: Instant) -> Self {
        Self {
            seen: (lease.session_id, lease.heartbeat_seq),
            since: now,
        }
    }

    /// Records a fresh reading of the lease and says how it looks.
    pub(crate) fn observe(&mut self, lease: &Lease, now: Instant) -> LeaseState {
        let current = (lease.session_id, lease.heartbeat_seq);
        if current != self.seen {
            self.seen = current;
            self.since = now;
        }
        let unchanged_for = now.saturating_duration_since(self.since);
        LeaseState::Held {
            holder: lease.clone(),
            unchanged_for,
            probably_stale: unchanged_for >= Duration::from_secs(lease.lease_seconds),
        }
    }
}

/// The OS-level lock on `local.lock`: one app instance per Library per machine. Held
/// for as long as this value lives; the OS releases it if the app dies.
#[derive(Debug)]
pub(crate) struct LocalLock {
    _file: File,
}

impl LocalLock {
    pub(crate) fn acquire(path: PathBuf) -> Result<Self, LibraryError> {
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|source| LibraryError::Io {
                path: path.clone(),
                source,
            })?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(TryLockError::WouldBlock) => Err(LibraryError::OpenOnThisMachine),
            Err(TryLockError::Error(source)) => Err(LibraryError::Io { path, source }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lease(seq: u64) -> Lease {
        Lease {
            library_id: LibraryId::new(),
            device_id: Uuid::new_v4(),
            device_name: "Laptop".into(),
            session_id: Uuid::nil(),
            heartbeat_seq: seq,
            heartbeat_at: 0,
            lease_seconds: 60,
            snapshot_generation: 1,
        }
    }

    fn state(s: LeaseState) -> (Duration, bool) {
        match s {
            LeaseState::Held {
                unchanged_for,
                probably_stale,
                ..
            } => (unchanged_for, probably_stale),
            LeaseState::Free => panic!("expected a held lease"),
        }
    }

    #[test]
    fn a_lease_whose_heartbeat_stops_becomes_probably_stale() {
        let start = Instant::now();
        let l = lease(1);
        let mut watch = LeaseWatch::new(&l, start);

        assert_eq!(
            state(watch.observe(&l, start + Duration::from_secs(59))),
            (Duration::from_secs(59), false)
        );
        assert_eq!(
            state(watch.observe(&l, start + Duration::from_secs(60))),
            (Duration::from_secs(60), true)
        );
    }

    #[test]
    fn an_advancing_heartbeat_keeps_a_lease_fresh_whatever_its_wall_clock_says() {
        let start = Instant::now();
        let mut l = lease(1);
        // The holder's clock is years behind; that must not matter.
        l.heartbeat_at = 0;
        let mut watch = LeaseWatch::new(&l, start);

        l.heartbeat_seq = 2;
        let (unchanged, stale) = state(watch.observe(&l, start + Duration::from_secs(50)));
        assert_eq!((unchanged, stale), (Duration::ZERO, false));
        let (_, stale) = state(watch.observe(&l, start + Duration::from_secs(100)));
        assert!(!stale);
    }

    #[test]
    fn lease_round_trips_through_lock_json() {
        let dir = tempfile::tempdir().unwrap();
        let l = lease(7);
        write_lease(dir.path(), &l).unwrap();

        assert_eq!(read_lease(&dir.path().join(LEASE_FILE)).unwrap(), Some(l));
        // Only lock.json is left: the temp file was renamed over it.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn an_unreadable_lease_counts_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(LEASE_FILE);
        std::fs::write(&path, "{ torn").unwrap();
        assert_eq!(read_lease(&path).unwrap(), None);
        assert_eq!(read_lease(&dir.path().join("absent.json")).unwrap(), None);
    }

    #[test]
    fn a_second_instance_on_this_machine_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.lock");
        let first = LocalLock::acquire(path.clone()).unwrap();

        assert!(matches!(
            LocalLock::acquire(path.clone()),
            Err(LibraryError::OpenOnThisMachine)
        ));
        drop(first);
        assert!(LocalLock::acquire(path).is_ok());
    }
}
