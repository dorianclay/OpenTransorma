//! Opening a Library, holding its lease while it is open, and closing it
//! (docs/spec/library-database.md, "Opening a Library" and "Lease").
//!
//! Opening never asks the user anything itself. Where the spec says the user decides,
//! the result says so: [`Opened::LeaseHeld`] for take over / wait / read-only, and
//! [`Library::divergence`] for keep theirs / keep ours.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use rusqlite::Connection;
use uuid::Uuid;

use super::lease::{LEASE_FILE, Lease, LeaseState, LeaseWatch, LocalLock, read_lease};
use super::migrations::{LATEST_VERSION, migrate, schema_version};
use super::snapshot::{
    PublishOutcome, SNAPSHOT_FILE, SnapshotMeta, conflicted_copies, copy_snapshot,
    inspect_snapshot, read_meta, remove_if_exists, replace_file,
};
use super::{
    Access, LIBRARY_FOLDER, Library, LibraryError, LibraryId, ReadOnlyReason, Session, configure,
};
use crate::app_data::{AppData, KnownLibrary, now_ms};

/// Marker file in app-data: the working copy has changes no Snapshot holds yet.
const UNPUBLISHED_MARKER: &str = "unpublished";

/// The result of opening a Library.
#[derive(Debug)]
pub enum Opened {
    /// Open, either for changes or read-only: see [`Library::access`]. If
    /// [`Library::divergence`] is set, ask the user before anything is published.
    Library(Library),
    /// Another device holds the lease. Ask the user: **Open read-only**, **Wait** or
    /// **Take over**. The app never takes over on its own.
    LeaseHeld(LeaseHeld),
}

/// What [`Library::heartbeat`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heartbeat {
    /// This device still holds the lease.
    Held,
    /// Another device took over the lease. The Library is now read-only here; tell the
    /// user.
    Lost(Lease),
}

/// A Library another device holds the lease on, waiting for the user's choice. This
/// device's OS lock on the Library is kept meanwhile.
#[derive(Debug)]
pub struct LeaseHeld {
    app: AppData,
    id: LibraryId,
    root_folder: PathBuf,
    local_lock: LocalLock,
    holder: Lease,
    watch: LeaseWatch,
}

enum LeaseMode {
    Ask,
    TakeOver,
    ReadOnly(Lease),
}

impl LeaseHeld {
    /// The device holding the lease, as last read.
    pub fn holder(&self) -> &Lease {
        &self.holder
    }

    /// Re-reads the lease, for the **Wait** choice. Call it periodically; once it
    /// returns [`LeaseState::Free`], call [`LeaseHeld::retry`].
    pub fn poll(&mut self) -> Result<LeaseState, LibraryError> {
        self.poll_at(Instant::now())
    }

    /// [`LeaseHeld::poll`] with the monotonic time given, for tests.
    pub fn poll_at(&mut self, now: Instant) -> Result<LeaseState, LibraryError> {
        let device_id = self.app.device()?.device_id;
        match other_holder(&self.root_folder.join(LIBRARY_FOLDER), device_id)? {
            None => Ok(LeaseState::Free),
            Some(holder) => {
                let state = self.watch.observe(&holder, now);
                self.holder = holder;
                Ok(state)
            }
        }
    }

    /// Opens again as if from scratch: for changes if the lease is now free, or another
    /// [`Opened::LeaseHeld`] if it isn't.
    pub fn retry(self) -> Result<Opened, LibraryError> {
        open_flow(
            &self.app,
            self.id,
            self.root_folder,
            LeaseMode::Ask,
            Some(self.local_lock),
        )
    }

    /// **Take over**: writes this device's lease over the other device's and opens for
    /// changes. If the other device publishes anyway, the generation check catches it.
    pub fn take_over(self) -> Result<Library, LibraryError> {
        let opened = open_flow(
            &self.app,
            self.id,
            self.root_folder,
            LeaseMode::TakeOver,
            Some(self.local_lock),
        )?;
        match opened {
            Opened::Library(library) => Ok(library),
            Opened::LeaseHeld(_) => unreachable!("taking over never asks again"),
        }
    }

    /// **Open read-only**: opens a copy of the current Snapshot without the lease.
    pub fn open_read_only(self) -> Result<Library, LibraryError> {
        let opened = open_flow(
            &self.app,
            self.id,
            self.root_folder,
            LeaseMode::ReadOnly(self.holder),
            Some(self.local_lock),
        )?;
        match opened {
            Opened::Library(library) => Ok(library),
            Opened::LeaseHeld(_) => unreachable!("opening read-only never asks again"),
        }
    }
}

impl Session {
    pub(super) fn new(device_id: Uuid, device_name: String) -> Self {
        Self {
            device_id,
            device_name,
            session_id: Uuid::new_v4(),
            heartbeat_seq: 0,
            lease_written: false,
        }
    }
}

impl Library {
    /// Opens a Library this device already knows.
    ///
    /// Reads `lock.json` and copies the Snapshot into app-data first (which downloads
    /// them if they are cloud-only), then takes the lease, then loads the working copy:
    /// the cached one if it belongs to this Library and is at least as new as the
    /// Snapshot, otherwise the Snapshot. A Snapshot from a newer app opens read-only.
    pub fn open(app: &AppData, id: LibraryId) -> Result<Opened, LibraryError> {
        let known = app
            .libraries()?
            .into_iter()
            .find(|l| l.library_id == id)
            .ok_or(LibraryError::Unknown(id))?;
        open_flow(app, id, known.root_folder, LeaseMode::Ask, None)
    }

    /// Opens the Library in `root_folder`, which this device may not know yet (for
    /// example a Root Folder synced from another device).
    pub fn open_folder(app: &AppData, root_folder: &Path) -> Result<Opened, LibraryError> {
        let root_folder = root_folder
            .canonicalize()
            .map_err(|source| LibraryError::Io {
                path: root_folder.to_owned(),
                source,
            })?;
        if let Some(known) = app
            .libraries()?
            .into_iter()
            .find(|l| l.root_folder == root_folder)
        {
            return open_flow(app, known.library_id, root_folder, LeaseMode::Ask, None);
        }
        let snapshot = root_folder.join(LIBRARY_FOLDER).join(SNAPSHOT_FILE);
        let meta = inspect_snapshot(&snapshot, false)?
            .ok_or_else(|| LibraryError::NotALibrary(root_folder.clone()))?;
        open_flow(app, meta.library_id, root_folder, LeaseMode::Ask, None)
    }

    /// Renews the lease. Call it every [`super::HEARTBEAT_INTERVAL`] while the Library is
    /// open for changes.
    pub fn heartbeat(&mut self) -> Result<Heartbeat, LibraryError> {
        if let Some(holder) = self.check_lease()? {
            return Ok(Heartbeat::Lost(holder));
        }
        self.require_read_write()?;
        let lease_written = self.session.as_ref().is_some_and(|s| s.lease_written);
        if lease_written || self.root_folder.join(LIBRARY_FOLDER).is_dir() {
            let generation = self.generation()?;
            self.write_own_lease(generation)?;
        }
        Ok(Heartbeat::Held)
    }

    /// Whether the working copy has changes no Snapshot holds yet.
    pub fn has_unpublished_changes(&self) -> bool {
        self.unpublished.load(Ordering::SeqCst)
    }

    /// Closes the Library: publishes unpublished changes, then releases the lease.
    ///
    /// The lease is kept if publishing didn't succeed, so other devices still see that
    /// this one has changes out; they are safe in the working copy and are published
    /// (or offered as a divergence) on the next open. `Ok(None)` for a read-only Library.
    pub fn close(mut self) -> Result<Option<PublishOutcome>, LibraryError> {
        if self.session.is_none() {
            return Ok(None);
        }
        let outcome = self.publish()?;
        if let (PublishOutcome::Published { .. } | PublishOutcome::UpToDate { .. }, Some(session)) =
            (&outcome, &self.session)
        {
            let path = self.root_folder.join(LIBRARY_FOLDER).join(LEASE_FILE);
            if read_lease(&path)?.is_some_and(|l| l.session_id == session.session_id) {
                remove_if_exists(&path);
            }
        }
        Ok(Some(outcome))
    }

    pub(crate) fn require_read_write(&self) -> Result<(), LibraryError> {
        match (&self.access, &self.session) {
            (Access::ReadWrite, Some(_)) => Ok(()),
            _ => Err(LibraryError::ReadOnly),
        }
    }

    /// The Snapshot generation the working copy was loaded from or last published as.
    pub(crate) fn generation(&self) -> Result<i64, LibraryError> {
        Ok(self
            .conn
            .query_row("SELECT generation FROM meta", [], |r| r.get(0))?)
    }

    /// Records that everything up to now is in the Snapshot.
    pub(crate) fn mark_published(&mut self) {
        self.unpublished.store(false, Ordering::SeqCst);
        remove_if_exists(&self.dir.join(UNPUBLISHED_MARKER));
    }

    /// Discards the working copy and loads `incoming` (a copy of a Snapshot) instead.
    pub(crate) fn replace_working_copy(&mut self, incoming: &Path) -> Result<(), LibraryError> {
        let old = std::mem::replace(&mut self.conn, Connection::open_in_memory()?);
        old.close().map_err(|(_, e)| e)?;
        remove_if_exists(&self.dir.join(UNPUBLISHED_MARKER));
        install_working_copy(&self.dir, incoming)?;
        let mut conn = open_working_copy(&self.dir)?;
        self.unpublished = track_changes(&mut conn, &self.dir, false)?;
        migrate(&mut conn)?;
        self.conn = conn;
        crate::tag_editor::completions::forget(self);
        Ok(())
    }
}

fn open_flow(
    app: &AppData,
    id: LibraryId,
    root_folder: PathBuf,
    mode: LeaseMode,
    local_lock: Option<LocalLock>,
) -> Result<Opened, LibraryError> {
    let dir = app.library_dir(id);
    std::fs::create_dir_all(&dir).map_err(|source| LibraryError::Io {
        path: dir.clone(),
        source,
    })?;
    // The OS lock comes first so that two instances on this machine never touch the
    // same files in app-data.
    let local_lock = match local_lock {
        Some(lock) => lock,
        None => LocalLock::acquire(dir.join("local.lock"))?,
    };
    let device = app.device()?;
    let folder = root_folder.join(LIBRARY_FOLDER);

    // 1. Make sure the lease and the Snapshot are local: read one, copy the other.
    let lease = read_lease(&folder.join(LEASE_FILE))?;
    let holder = other_holder(&folder, device.device_id)?;
    let snapshot_path = folder.join(SNAPSHOT_FILE);
    let incoming = dir.join("incoming.db");
    let snapshot = if snapshot_path.exists() {
        copy_snapshot(&snapshot_path, &incoming)?;
        inspect_snapshot(&incoming, true)?
    } else {
        remove_if_exists(&incoming);
        None
    };
    if snapshot.as_ref().is_some_and(|m| m.library_id != id) {
        remove_if_exists(&incoming);
        return Err(LibraryError::WrongSnapshot(folder));
    }
    let remember = |app: &AppData| {
        app.remember_library(KnownLibrary {
            library_id: id,
            root_folder: root_folder.clone(),
            last_opened_at: now_ms(),
        })
    };

    // 2. A Snapshot from a newer app: read-only, and no lease is needed for that.
    if let Some(found) = snapshot
        .as_ref()
        .map(|m| m.schema_version)
        .filter(|&v| v > LATEST_VERSION)
    {
        let conn = read_only_copy(&dir, &incoming)?;
        remember(app)?;
        return Ok(Opened::Library(read_only_library(
            id,
            root_folder.clone(),
            dir,
            conn,
            local_lock,
            ReadOnlyReason::NewerSchema { found },
        )));
    }

    // 3. The lease.
    match (mode, holder) {
        (LeaseMode::Ask, Some(holder)) => {
            remove_if_exists(&incoming);
            return Ok(Opened::LeaseHeld(LeaseHeld {
                app: app.clone(),
                id,
                watch: LeaseWatch::new(&holder, Instant::now()),
                holder,
                root_folder,
                local_lock,
            }));
        }
        (LeaseMode::ReadOnly(holder), _) => {
            if snapshot.is_none() {
                return Err(LibraryError::NotALibrary(root_folder));
            }
            let conn = read_only_copy(&dir, &incoming)?;
            remember(app)?;
            return Ok(Opened::Library(read_only_library(
                id,
                root_folder.clone(),
                dir,
                conn,
                local_lock,
                ReadOnlyReason::OpenElsewhere { holder },
            )));
        }
        (LeaseMode::Ask | LeaseMode::TakeOver, _) => {}
    }
    // Our own device's lease, still there: the last session was killed before it
    // could publish and release.
    let crashed = lease
        .as_ref()
        .is_some_and(|l| l.device_id == device.device_id);
    let unpublished = crashed || dir.join(UNPUBLISHED_MARKER).exists();

    // 4. The working copy: reuse it, or replace it with the Snapshot.
    let working_path = dir.join("working.db");
    let working = if working_path.exists() {
        let conn = Connection::open(&working_path)?;
        read_meta(&conn).ok().flatten()
    } else {
        None
    };
    let reuse = match (&working, &snapshot) {
        (Some(w), _) if w.library_id != id => {
            if snapshot.is_none() {
                return Err(LibraryError::WrongWorkingCopy { expected: id });
            }
            false
        }
        (Some(_), None) => true,
        (None, None) if working_path.exists() => {
            return Err(LibraryError::WrongWorkingCopy { expected: id });
        }
        (None, None) => return Err(LibraryError::WorkingCopyMissing(id)),
        (None, Some(_)) => false,
        // A newer Snapshot replaces the working copy unless that would throw away
        // unpublished changes; then it is a divergence for the user.
        (Some(w), Some(s)) => {
            w.generation >= s.generation
                || unpublished
                || own_unfinished_publish(w, s, device.device_id)
        }
    };
    if !reuse {
        install_working_copy(&dir, &incoming)?;
    }
    remove_if_exists(&incoming);
    let mut conn = open_working_copy(&dir)?;

    // A working copy from a newer app (this app was downgraded): read-only.
    let found = schema_version(&conn)?;
    if found > LATEST_VERSION {
        conn.pragma_update(None, "query_only", true)?;
        remember(app)?;
        return Ok(Opened::Library(read_only_library(
            id,
            root_folder.clone(),
            dir,
            conn,
            local_lock,
            ReadOnlyReason::NewerSchema { found },
        )));
    }
    // The last session was killed between renaming its Snapshot into place and
    // recording that in the working copy: the two hold the same data.
    if let (true, Some(w), Some(s)) = (reuse, &working, &snapshot)
        && own_unfinished_publish(w, s, device.device_id)
    {
        conn.execute(
            "UPDATE meta SET generation = ?1, parent_generation = ?2,
                             writer_device_id = ?3, written_at = ?4",
            (
                s.generation,
                s.parent_generation,
                device.device_id.as_bytes(),
                s.written_at,
            ),
        )?;
    }
    let unpublished = track_changes(&mut conn, &dir, reuse && unpublished)?;
    if !unpublished.load(Ordering::SeqCst) {
        remove_if_exists(&dir.join(UNPUBLISHED_MARKER));
    }
    // Changes made by migrating count as unpublished: the Snapshot must catch up.
    migrate(&mut conn)?;

    let mut library = Library {
        id,
        root_folder: root_folder.clone(),
        dir: dir.clone(),
        conn,
        access: Access::ReadWrite,
        session: Some(Session::new(device.device_id, app.device_name())),
        divergence: None,
        unpublished,
        completions: Default::default(),
        _local_lock: local_lock,
    };
    library.fold_plays_logged();

    // 5. Look for divergence; the user resolves it before anything is published.
    let generation = library.generation()?;
    let snapshots = library.find_snapshots()?;
    library.divergence = library.diverged(generation, &snapshots);

    // 6. Take the lease, and clear away what earlier sessions of this device left.
    if folder.is_dir() {
        let lease_generation = snapshot.as_ref().map_or(generation, |s| s.generation);
        library.write_own_lease(lease_generation)?;
        for copy in conflicted_copies(&folder, "lock", "json")? {
            remove_if_exists(&copy);
        }
        remove_own_temp_files(&folder, device.device_id);
    }
    remember(app)?;
    Ok(Opened::Library(library))
}

/// The lease of another device in `lock.json` or one of its conflicted copies.
fn other_holder(folder: &Path, device_id: Uuid) -> Result<Option<Lease>, LibraryError> {
    let mut leases = vec![read_lease(&folder.join(LEASE_FILE))?];
    for copy in conflicted_copies(folder, "lock", "json")? {
        leases.push(read_lease(&copy)?);
    }
    Ok(leases
        .into_iter()
        .flatten()
        .find(|l| l.device_id != device_id))
}

/// Puts a downloaded Snapshot in place of the working copy.
fn install_working_copy(dir: &Path, incoming: &Path) -> Result<(), LibraryError> {
    // A WAL left from the old working copy must never be applied to the new one.
    for stale in ["working.db-wal", "working.db-shm"] {
        remove_if_exists(&dir.join(stale));
    }
    let working = dir.join("working.db");
    replace_file(incoming, &working).map_err(|source| LibraryError::Io {
        path: working,
        source,
    })
}

fn open_working_copy(dir: &Path) -> Result<Connection, LibraryError> {
    let conn = Connection::open(dir.join("working.db"))?;
    configure(&conn)?;
    Ok(conn)
}

/// Opens a downloaded Snapshot copy for reading only, as `readonly.db` in app-data.
fn read_only_copy(dir: &Path, incoming: &Path) -> Result<Connection, LibraryError> {
    let path = dir.join("readonly.db");
    replace_file(incoming, &path).map_err(|source| LibraryError::Io {
        path: path.clone(),
        source,
    })?;
    let conn = Connection::open(&path)?;
    conn.pragma_update(None, "query_only", true)?;
    Ok(conn)
}

fn read_only_library(
    id: LibraryId,
    root_folder: PathBuf,
    dir: PathBuf,
    conn: Connection,
    local_lock: LocalLock,
    reason: ReadOnlyReason,
) -> Library {
    Library {
        id,
        root_folder,
        dir,
        conn,
        access: Access::ReadOnly(reason),
        session: None,
        divergence: None,
        unpublished: Arc::new(AtomicBool::new(false)),
        completions: Default::default(),
        _local_lock: local_lock,
    }
}

/// The Snapshot is this device's own publish of the working copy's generation, whose
/// bookkeeping never ran.
fn own_unfinished_publish(
    working: &SnapshotMeta,
    snapshot: &SnapshotMeta,
    device_id: Uuid,
) -> bool {
    snapshot.generation > working.generation
        && snapshot.parent_generation == Some(working.generation)
        && snapshot.writer_device_id == Some(device_id)
}

/// Watches `conn` for commits. The first commit after a publish writes the
/// `unpublished` marker before the commit lands, so a killed app still knows on the
/// next open that the working copy holds changes no Snapshot has.
pub(super) fn track_changes(
    conn: &mut Connection,
    dir: &Path,
    already_unpublished: bool,
) -> Result<Arc<AtomicBool>, LibraryError> {
    let marker = dir.join(UNPUBLISHED_MARKER);
    if already_unpublished {
        std::fs::write(&marker, b"").map_err(|source| LibraryError::Io {
            path: marker.clone(),
            source,
        })?;
    }
    let flag = Arc::new(AtomicBool::new(already_unpublished));
    let hook_flag = Arc::clone(&flag);
    conn.commit_hook(Some(move || {
        if !hook_flag.swap(true, Ordering::SeqCst)
            && let Err(e) = std::fs::write(&marker, b"")
        {
            log::warn!(
                "could not write {}: {e}",
                marker.file_name().unwrap_or_default().display()
            );
        }
        false
    }))?;
    Ok(flag)
}

/// Removes temp files a killed session of this device left in `.opentransorma/`.
/// Other devices' temp files are left alone: they may be mid-publish.
fn remove_own_temp_files(folder: &Path, device_id: Uuid) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let ours = [
        format!("{SNAPSHOT_FILE}.tmp-{device_id}-"),
        format!("{LEASE_FILE}.tmp-{device_id}-"),
    ];
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        if ours
            .iter()
            .any(|prefix| name.to_string_lossy().starts_with(prefix.as_str()))
        {
            remove_if_exists(&entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::library::lease::LEASE_SECONDS;
    use crate::library::{Divergence, DivergenceChoice};

    /// One Root Folder shared by two devices, each with its own app-data.
    struct Fixture {
        dir: tempfile::TempDir,
        laptop: AppData,
        desktop: AppData,
        music: PathBuf,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let laptop = AppData::at(dir.path().join("laptop")).with_device_name("Laptop");
        let desktop = AppData::at(dir.path().join("desktop")).with_device_name("Desktop");
        let music = dir.path().join("Music");
        std::fs::create_dir(&music).unwrap();
        Fixture {
            laptop,
            desktop,
            music: music.canonicalize().unwrap(),
            dir,
        }
    }

    impl Fixture {
        fn folder(&self) -> PathBuf {
            self.music.join(LIBRARY_FOLDER)
        }

        fn snapshot(&self) -> PathBuf {
            self.folder().join(SNAPSHOT_FILE)
        }

        fn lease(&self) -> Option<Lease> {
            read_lease(&self.folder().join(LEASE_FILE)).unwrap()
        }

        /// Playlist names in a Snapshot, read from a copy as the app would.
        fn playlists_in(&self, snapshot: &Path) -> Vec<String> {
            let copy = self.dir.path().join("inspect.db");
            std::fs::copy(snapshot, &copy).unwrap();
            let names = playlists(&Connection::open(&copy).unwrap());
            std::fs::remove_file(&copy).unwrap();
            names
        }
    }

    fn playlists(conn: &Connection) -> Vec<String> {
        let mut stmt = conn
            .prepare("SELECT name FROM playlist ORDER BY name")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn add_playlist(library: &Library, name: &str) {
        library
            .conn()
            .execute(
                "INSERT INTO playlist (id, name, ord) VALUES (?1, ?2, 0)",
                (Uuid::now_v7().as_bytes(), name),
            )
            .unwrap();
    }

    fn library(opened: Opened) -> Library {
        match opened {
            Opened::Library(library) => library,
            Opened::LeaseHeld(held) => panic!("lease held by {:?}", held.holder()),
        }
    }

    fn lease_held(opened: Opened) -> LeaseHeld {
        match opened {
            Opened::LeaseHeld(held) => held,
            Opened::Library(library) => panic!("opened {library:?}"),
        }
    }

    fn published(outcome: PublishOutcome) -> i64 {
        match outcome {
            PublishOutcome::Published { generation } => generation,
            other => panic!("expected a publish, got {other:?}"),
        }
    }

    fn diverged(outcome: PublishOutcome) -> Divergence {
        match outcome {
            PublishOutcome::Diverged(d) => d,
            other => panic!("expected a divergence, got {other:?}"),
        }
    }

    #[test]
    fn publishing_writes_a_single_file_rollback_journal_snapshot() {
        let f = fixture();
        let mut lib = Library::create(&f.laptop, &f.music).unwrap();
        add_playlist(&lib, "Mix");
        assert!(lib.has_unpublished_changes());

        assert_eq!(published(lib.publish().unwrap()), 1);

        // Bytes 18 and 19 of the header are 1 for rollback-journal mode (2 for WAL).
        let header = std::fs::read(f.snapshot()).unwrap();
        assert_eq!(&header[18..20], &[1, 1]);
        let mut names: Vec<_> = std::fs::read_dir(f.folder())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, [SNAPSHOT_FILE, LEASE_FILE]);

        let meta = inspect_snapshot(&f.snapshot(), true).unwrap().unwrap();
        let device = f.laptop.device().unwrap().device_id;
        assert_eq!(meta.library_id, lib.id());
        assert_eq!(meta.generation, 1);
        assert_eq!(meta.parent_generation, Some(0));
        assert_eq!(meta.writer_device_id, Some(device));
        assert_eq!(lib.generation().unwrap(), 1);
        assert_eq!(f.playlists_in(&f.snapshot()), ["Mix"]);

        let lease = f.lease().unwrap();
        assert_eq!(lease.device_id, device);
        assert_eq!(lease.device_name, "Laptop");
        assert_eq!(lease.snapshot_generation, 1);
        assert_eq!(lease.lease_seconds, LEASE_SECONDS);

        // Nothing changed, so nothing is published; reading doesn't count as a change.
        assert!(!lib.has_unpublished_changes());
        playlists(lib.conn());
        assert!(!lib.has_unpublished_changes());
        assert_eq!(
            lib.publish().unwrap(),
            PublishOutcome::UpToDate { generation: 1 }
        );
        add_playlist(&lib, "Second");
        assert_eq!(published(lib.publish().unwrap()), 2);
        let meta = inspect_snapshot(&f.snapshot(), false).unwrap().unwrap();
        assert_eq!(meta.parent_generation, Some(1));
    }

    #[test]
    fn heartbeats_advance_the_lease_and_close_releases_it() {
        let f = fixture();
        let mut lib = Library::create(&f.laptop, &f.music).unwrap();
        // Before the first publish there is no .opentransorma/ to put a lease in.
        assert_eq!(lib.heartbeat().unwrap(), Heartbeat::Held);
        assert!(!f.folder().exists());

        lib.publish().unwrap();
        let first = f.lease().unwrap().heartbeat_seq;
        assert_eq!(lib.heartbeat().unwrap(), Heartbeat::Held);
        assert_eq!(f.lease().unwrap().heartbeat_seq, first + 1);

        add_playlist(&lib, "Unsaved");
        assert_eq!(
            lib.close().unwrap(),
            Some(PublishOutcome::Published { generation: 2 })
        );
        assert_eq!(f.lease(), None);
        assert_eq!(f.playlists_in(&f.snapshot()), ["Unsaved"]);
    }

    #[test]
    fn killing_the_app_mid_publish_never_corrupts_the_snapshot() {
        let f = fixture();
        let mut lib = Library::create(&f.laptop, &f.music).unwrap();
        let id = lib.id();
        add_playlist(&lib, "Published");
        lib.publish().unwrap();
        add_playlist(&lib, "Unpublished");

        // Killed after writing the temp file, before the rename: leave a half-done temp
        // file where the publish puts it, then drop the Library without closing.
        let session = lib.session.as_ref().unwrap();
        let tmp = f.folder().join(format!(
            "{SNAPSHOT_FILE}.tmp-{}-{}",
            session.device_id, session.session_id
        ));
        std::fs::write(&tmp, b"SQLite format 3\0 torn").unwrap();
        drop(lib);

        // The Snapshot is the last complete one.
        let meta = inspect_snapshot(&f.snapshot(), true).unwrap().unwrap();
        assert_eq!(meta.generation, 1);
        assert_eq!(f.playlists_in(&f.snapshot()), ["Published"]);

        // Reopening cleans up, still has the unpublished change, and publishes it.
        let mut lib = library(Library::open(&f.laptop, id).unwrap());
        assert!(!tmp.exists());
        assert!(lib.divergence().is_none());
        assert!(lib.has_unpublished_changes());
        assert_eq!(published(lib.publish().unwrap()), 2);
        assert_eq!(f.playlists_in(&f.snapshot()), ["Published", "Unpublished"]);
    }

    #[test]
    fn unpublished_changes_survive_a_kill_even_if_another_device_releases_the_lease() {
        let f = fixture();
        let mut lib = Library::create(&f.laptop, &f.music).unwrap();
        let id = lib.id();
        lib.publish().unwrap();
        add_playlist(&lib, "Laptop only");
        drop(lib); // killed: no heartbeat, no close

        let desktop = lease_held(Library::open_folder(&f.desktop, &f.music).unwrap());
        let desktop = desktop.take_over().unwrap();
        add_playlist(&desktop, "Desktop");
        desktop.close().unwrap();
        assert_eq!(f.lease(), None);

        // The laptop's change was never published and the Snapshot moved on: that is a
        // divergence for the user, not something to throw away.
        let mut lib = library(Library::open(&f.laptop, id).unwrap());
        let divergence = lib.divergence().unwrap().clone();
        assert_eq!(divergence.expected_generation, 1);
        assert_eq!(divergence.snapshots[0].meta.as_ref().unwrap().generation, 2);
        assert_eq!(playlists(lib.conn()), ["Laptop only"]);
        assert_eq!(lib.publish().unwrap(), PublishOutcome::Diverged(divergence));
    }

    #[test]
    fn being_killed_between_rename_and_bookkeeping_is_not_a_divergence() {
        let f = fixture();
        let mut lib = Library::create(&f.laptop, &f.music).unwrap();
        let id = lib.id();
        lib.publish().unwrap();
        add_playlist(&lib, "Mix");
        lib.publish().unwrap();
        // Undo the bookkeeping, as if the app died right after the rename.
        lib.conn()
            .execute("UPDATE meta SET generation = 1, parent_generation = 0", [])
            .unwrap();
        drop(lib);

        let lib = library(Library::open(&f.laptop, id).unwrap());
        assert!(lib.divergence().is_none());
        assert_eq!(lib.generation().unwrap(), 2);
    }

    #[test]
    fn a_second_device_is_asked_while_the_lease_is_fresh() {
        let f = fixture();
        let mut laptop = Library::create(&f.laptop, &f.music).unwrap();
        add_playlist(&laptop, "Mix");
        laptop.publish().unwrap();

        let mut held = lease_held(Library::open_folder(&f.desktop, &f.music).unwrap());
        assert_eq!(held.holder().device_name, "Laptop");
        assert_eq!(held.holder().library_id, laptop.id());

        // Wait: the heartbeat keeps advancing, so the lease never looks stale, whatever
        // the laptop's wall clock says.
        let start = Instant::now();
        let minutes = |m: u64| start + Duration::from_secs(m * 60);
        let LeaseState::Held { probably_stale, .. } = held.poll_at(minutes(20)).unwrap() else {
            panic!("lease should be held");
        };
        assert!(!probably_stale);
        laptop.heartbeat().unwrap();
        let LeaseState::Held {
            unchanged_for,
            probably_stale,
            ..
        } = held.poll_at(minutes(40)).unwrap()
        else {
            panic!("lease should be held");
        };
        assert_eq!((unchanged_for, probably_stale), (Duration::ZERO, false));

        // The laptop goes quiet (asleep or killed): the lease becomes probably stale,
        // but nothing happens until the user chooses.
        let LeaseState::Held { probably_stale, .. } = held.poll_at(minutes(70)).unwrap() else {
            panic!("lease should be held");
        };
        assert!(probably_stale);
        assert_eq!(f.lease().unwrap().device_name, "Laptop");

        // Take over.
        let mut desktop = held.take_over().unwrap();
        assert_eq!(desktop.access(), &Access::ReadWrite);
        assert_eq!(playlists(desktop.conn()), ["Mix"]);
        assert_eq!(f.lease().unwrap().device_name, "Desktop");

        // The laptop finds out on its next heartbeat and stops publishing.
        let Heartbeat::Lost(holder) = laptop.heartbeat().unwrap() else {
            panic!("the laptop should have lost the lease");
        };
        assert_eq!(holder.device_name, "Desktop");
        assert!(laptop.is_read_only());
        add_playlist(&laptop, "Too late");
        assert!(matches!(
            laptop.publish().unwrap(),
            PublishOutcome::LeaseLost(_)
        ));
        assert_eq!(f.playlists_in(&f.snapshot()), ["Mix"]);

        add_playlist(&desktop, "Desktop");
        assert_eq!(published(desktop.publish().unwrap()), 2);
    }

    #[test]
    fn a_second_device_can_open_read_only_or_wait() {
        let f = fixture();
        let mut laptop = Library::create(&f.laptop, &f.music).unwrap();
        add_playlist(&laptop, "Mix");
        laptop.publish().unwrap();

        let held = lease_held(Library::open_folder(&f.desktop, &f.music).unwrap());
        let read_only = held.open_read_only().unwrap();
        assert!(matches!(
            read_only.access(),
            Access::ReadOnly(ReadOnlyReason::OpenElsewhere { holder })
                if holder.device_name == "Laptop"
        ));
        assert_eq!(playlists(read_only.conn()), ["Mix"]);
        assert!(
            read_only
                .conn()
                .execute("DELETE FROM playlist", [])
                .is_err()
        );
        drop(read_only);
        // Reading didn't touch the laptop's lease.
        assert_eq!(f.lease().unwrap().device_name, "Laptop");

        let mut held = lease_held(Library::open_folder(&f.desktop, &f.music).unwrap());
        assert!(matches!(held.poll().unwrap(), LeaseState::Held { .. }));
        laptop.close().unwrap();
        assert_eq!(held.poll().unwrap(), LeaseState::Free);
        let desktop = library(held.retry().unwrap());
        assert_eq!(desktop.access(), &Access::ReadWrite);
        assert_eq!(f.lease().unwrap().device_name, "Desktop");
    }

    #[test]
    fn opening_reuses_or_replaces_the_working_copy_by_generation() {
        let f = fixture();
        let laptop = Library::create(&f.laptop, &f.music).unwrap();
        let id = laptop.id();
        add_playlist(&laptop, "Mix");
        laptop.close().unwrap();

        // A device that never saw the Library gets it from the Snapshot.
        let desktop = library(Library::open_folder(&f.desktop, &f.music).unwrap());
        assert_eq!(f.desktop.libraries().unwrap()[0].library_id, id);
        assert_eq!(playlists(desktop.conn()), ["Mix"]);
        add_playlist(&desktop, "From desktop");
        desktop.close().unwrap();

        // The laptop's working copy is older and has nothing unpublished: replaced.
        let laptop = library(Library::open(&f.laptop, id).unwrap());
        assert!(laptop.divergence().is_none());
        assert!(!laptop.has_unpublished_changes());
        assert_eq!(laptop.generation().unwrap(), 2);
        assert_eq!(playlists(laptop.conn()), ["From desktop", "Mix"]);
        drop(laptop);

        // Opening again with nothing new reuses the working copy as it is.
        let laptop = library(Library::open(&f.laptop, id).unwrap());
        assert_eq!(laptop.generation().unwrap(), 2);
        assert!(laptop.divergence().is_none());
    }

    /// The laptop publishes generation 1 and keeps the lease. The desktop, which never
    /// saw that lease (offline), publishes generation 2.
    fn publish_behind_the_laptops_back(f: &Fixture) -> Library {
        let mut laptop = Library::create(&f.laptop, &f.music).unwrap();
        add_playlist(&laptop, "Shared");
        laptop.publish().unwrap();
        let laptop_lease = std::fs::read(f.folder().join(LEASE_FILE)).unwrap();

        let held = lease_held(Library::open_folder(&f.desktop, &f.music).unwrap());
        let mut desktop = held.take_over().unwrap();
        add_playlist(&desktop, "Desktop");
        desktop.publish().unwrap();
        drop(desktop);
        // The laptop's own lease is what it sees, as if the desktop's never arrived.
        std::fs::write(f.folder().join(LEASE_FILE), laptop_lease).unwrap();
        laptop
    }

    #[test]
    fn a_generation_mismatch_stops_publishing_and_asks_the_user() {
        let f = fixture();
        let mut laptop = publish_behind_the_laptops_back(&f);
        add_playlist(&laptop, "Laptop");

        let divergence = diverged(laptop.publish().unwrap());
        assert_eq!(divergence.expected_generation, 1);
        assert_eq!(divergence.snapshots.len(), 1);
        assert_eq!(divergence.snapshots[0].meta.as_ref().unwrap().generation, 2);
        // Nothing was published, and it stays stopped until the user decides.
        assert_eq!(f.playlists_in(&f.snapshot()), ["Desktop", "Shared"]);
        assert_eq!(laptop.divergence(), Some(&divergence));
        assert!(matches!(
            laptop.publish().unwrap(),
            PublishOutcome::Diverged(_)
        ));

        let outcome = laptop.resolve_divergence(DivergenceChoice::KeepOurs);
        assert_eq!(published(outcome.unwrap()), 3);
        assert!(laptop.divergence().is_none());
        assert_eq!(f.playlists_in(&f.snapshot()), ["Laptop", "Shared"]);
    }

    #[test]
    fn keeping_theirs_replaces_the_working_copy() {
        let f = fixture();
        let mut laptop = publish_behind_the_laptops_back(&f);
        add_playlist(&laptop, "Laptop");
        diverged(laptop.publish().unwrap());

        let choice = DivergenceChoice::KeepTheirs(f.snapshot());
        assert_eq!(published(laptop.resolve_divergence(choice).unwrap()), 3);
        assert_eq!(playlists(laptop.conn()), ["Desktop", "Shared"]);
        assert_eq!(f.playlists_in(&f.snapshot()), ["Desktop", "Shared"]);
        assert!(!laptop.has_unpublished_changes());
        // The working copy keeps tracking changes after being replaced.
        add_playlist(&laptop, "After");
        assert!(laptop.has_unpublished_changes());
    }

    #[test]
    fn conflicted_copies_stop_publishing_until_resolved() {
        let f = fixture();
        let mut lib = Library::create(&f.laptop, &f.music).unwrap();
        let id = lib.id();
        add_playlist(&lib, "Mix");
        lib.publish().unwrap();
        let copy = f
            .folder()
            .join("library (Desktop's conflicted copy 2026-12-04).db");
        std::fs::copy(f.snapshot(), &copy).unwrap();
        add_playlist(&lib, "More");

        let divergence = diverged(lib.publish().unwrap());
        let copies: Vec<_> = divergence.conflicted_copies().map(|s| &s.path).collect();
        assert_eq!(copies, [&copy]);
        // Closing can't publish, so the lease stays to warn other devices.
        assert!(matches!(
            lib.close().unwrap(),
            Some(PublishOutcome::Diverged(_))
        ));
        assert!(f.lease().is_some());

        // Still diverged on the next open.
        let mut lib = library(Library::open(&f.laptop, id).unwrap());
        assert!(lib.divergence().is_some());

        let choice = DivergenceChoice::KeepTheirs(copy.clone());
        published(lib.resolve_divergence(choice).unwrap());
        assert!(!copy.exists());
        assert_eq!(f.playlists_in(&f.snapshot()), ["Mix"]);
        assert!(lib.divergence().is_none());
    }

    #[test]
    fn an_older_app_opens_a_newer_snapshot_read_only() {
        let f = fixture();
        let lib = Library::create(&f.laptop, &f.music).unwrap();
        let id = lib.id();
        add_playlist(&lib, "Mix");
        lib.close().unwrap();
        // A newer app publishes schema LATEST_VERSION + 1.
        Connection::open(f.snapshot())
            .unwrap()
            .pragma_update(None, "user_version", LATEST_VERSION + 1)
            .unwrap();
        let newer = std::fs::read(f.snapshot()).unwrap();

        for opened in [
            Library::open(&f.laptop, id).unwrap(),
            Library::open_folder(&f.desktop, &f.music).unwrap(),
        ] {
            let lib = library(opened);
            assert_eq!(
                lib.access(),
                &Access::ReadOnly(ReadOnlyReason::NewerSchema {
                    found: LATEST_VERSION + 1
                })
            );
            assert_eq!(playlists(lib.conn()), ["Mix"]);
            assert!(matches!(lib.close(), Ok(None)));
        }
        // Neither device took the lease or touched the Snapshot.
        assert_eq!(f.lease(), None);
        assert_eq!(std::fs::read(f.snapshot()).unwrap(), newer);
    }

    #[test]
    fn opening_a_folder_without_a_library_fails() {
        let f = fixture();
        assert!(matches!(
            Library::open_folder(&f.desktop, &f.music),
            Err(LibraryError::NotALibrary(_))
        ));
    }
}
