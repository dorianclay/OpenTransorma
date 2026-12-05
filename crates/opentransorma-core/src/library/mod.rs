//! A Library and its working copy: the live SQLite database in app-data that the app
//! reads and writes, published to the Root Folder as a Snapshot
//! (docs/adr/0002-library-database-snapshot-layout.md).
//!
//! There is no global "current Library" (hook H1): every core API takes a [`Library`].
//!
//! The core starts no threads or timers. While a Library is open for changes the app
//! calls [`Library::heartbeat`] every [`HEARTBEAT_INTERVAL`] and [`Library::publish`]
//! every [`PUBLISH_INTERVAL`] and on suspend, and [`Library::close`] on close or quit.

pub mod lease;
pub mod migrations;
mod plays;
mod session;
pub mod snapshot;
pub mod songs;

use std::cell::RefCell;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::app_data::{AppData, AppDataError, KnownLibrary, now_ms};
use lease::LocalLock;
pub use lease::{HEARTBEAT_INTERVAL, Lease, LeaseState};
use migrations::{LATEST_VERSION, MigrationError, migrate};
pub use plays::{EVENTS_FOLDER, PLAY_EVENT_VERSION, Play, PlayStats};
pub use session::{Heartbeat, LeaseHeld, Opened};
pub use snapshot::{
    Divergence, DivergenceChoice, PUBLISH_INTERVAL, PublishOutcome, SnapshotFile, SnapshotMeta,
};

/// The folder inside a Root Folder that holds the Snapshot, lease and Play logs.
pub const LIBRARY_FOLDER: &str = ".opentransorma";

/// A Library's permanent identity, shared by every device that opens it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LibraryId(Uuid);

impl LibraryId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for LibraryId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for LibraryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for LibraryId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::from_str(s).map(Self)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("{0} is not a folder")]
    NotAFolder(PathBuf),
    #[error("{0} already holds a Library; open it instead of creating a new one")]
    AlreadyALibrary(PathBuf),
    #[error("this device already has a Library for {0}")]
    AlreadyKnown(PathBuf),
    #[error("this device doesn't know Library {0}")]
    Unknown(LibraryId),
    #[error("the working copy of Library {0} is missing")]
    WorkingCopyMissing(LibraryId),
    #[error("the working copy for Library {expected} belongs to another Library")]
    WrongWorkingCopy { expected: LibraryId },
    #[error("{0} holds no Library")]
    NotALibrary(PathBuf),
    #[error("the Snapshot in {0} belongs to another Library")]
    WrongSnapshot(PathBuf),
    #[error("{0} is not a readable Library Database")]
    DamagedSnapshot(PathBuf),
    #[error("{0} is not a copy of this Library's Snapshot")]
    NotASnapshotCopy(PathBuf),
    #[error("the new Snapshot failed its check: {0}")]
    SnapshotCheckFailed(String),
    #[error("Library save pending: could not replace the Snapshot: {source}")]
    SavePending { source: std::io::Error },
    #[error("this Library is already open in another OpenTransorma window on this computer")]
    OpenOnThisMachine,
    #[error("this Library is open read-only")]
    ReadOnly,
    #[error("{0} can't be used by SQLite (not valid Unicode)")]
    UnsupportedPath(PathBuf),
    #[error(transparent)]
    AppData(#[from] AppDataError),
    #[error(transparent)]
    Migration(#[from] MigrationError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

/// Whether this device may change the Library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    /// This device holds the lease; changes are published as Snapshots.
    ReadWrite,
    ReadOnly(ReadOnlyReason),
}

/// Why a Library is open read-only. Each one is something to tell the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadOnlyReason {
    /// The Library was saved by a newer version of the app: ask the user to update.
    NewerSchema { found: u32 },
    /// Another device holds the lease and the user chose to open read-only.
    OpenElsewhere { holder: Lease },
    /// Another device took over the lease while this one had the Library open.
    LeaseLost { holder: Lease },
}

/// This device's hold on the lease, while open for changes.
#[derive(Debug)]
struct Session {
    device_id: Uuid,
    device_name: String,
    session_id: Uuid,
    heartbeat_seq: u64,
    /// `lock.json` is only written once `.opentransorma/` exists, i.e. once the Library
    /// has been published.
    lease_written: bool,
}

/// An open Library: the handle every core API call takes.
pub struct Library {
    id: LibraryId,
    root_folder: PathBuf,
    /// This Library's folder in app-data.
    dir: PathBuf,
    conn: Connection,
    access: Access,
    /// `Some` while this device holds (or will write) the lease.
    session: Option<Session>,
    divergence: Option<Divergence>,
    /// The working copy has changes no Snapshot holds yet. Set by a commit hook, which
    /// also writes the `unpublished` marker in app-data so a killed app knows on the next
    /// open.
    unpublished: Arc<AtomicBool>,
    /// The tag editor's completions, listed once and kept until the Library changes.
    pub(crate) completions: Box<RefCell<crate::tag_editor::completions::Cache>>,
    _local_lock: LocalLock,
}

impl fmt::Debug for Library {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Library")
            .field("id", &self.id)
            .field("root_folder", &self.root_folder)
            .field("access", &self.access)
            .finish_non_exhaustive()
    }
}

impl Library {
    /// Makes `root_folder` a new Library: gives it a `library_id`, creates its working
    /// copy at the latest schema and records it in `libraries.json`.
    ///
    /// The new Library is open for changes on this device. Nothing is written into the
    /// Root Folder yet: the first [`Library::publish`] writes the Snapshot and the lease.
    pub fn create(app: &AppData, root_folder: &Path) -> Result<Self, LibraryError> {
        let io_err = |source| LibraryError::Io {
            path: root_folder.to_owned(),
            source,
        };
        let root_folder = root_folder.canonicalize().map_err(io_err)?;
        if !root_folder.is_dir() {
            return Err(LibraryError::NotAFolder(root_folder));
        }
        if root_folder.join(LIBRARY_FOLDER).join("library.db").exists() {
            return Err(LibraryError::AlreadyALibrary(root_folder));
        }
        if app
            .libraries()?
            .iter()
            .any(|l| l.root_folder == root_folder)
        {
            return Err(LibraryError::AlreadyKnown(root_folder));
        }

        let id = LibraryId::new();
        let dir = app.library_dir(id);
        std::fs::create_dir_all(&dir).map_err(|source| LibraryError::Io {
            path: dir.clone(),
            source,
        })?;
        let local_lock = LocalLock::acquire(dir.join("local.lock"))?;
        let device = app.device()?;
        let mut conn = Connection::open(dir.join("working.db"))?;
        configure(&conn)?;
        // Never published, so everything is unpublished.
        let unpublished = session::track_changes(&mut conn, &dir, true)?;
        migrate(&mut conn)?;

        let label = root_folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root_folder.display().to_string());
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO meta (singleton, library_id, generation, schema_version)
             VALUES (1, ?1, 0, ?2)",
            (id.0.as_bytes(), LATEST_VERSION),
        )?;
        tx.execute(
            "INSERT INTO root_folder (id, label) VALUES (1, ?1)",
            [label],
        )?;
        tx.commit()?;

        app.remember_library(KnownLibrary {
            library_id: id,
            root_folder: root_folder.clone(),
            last_opened_at: now_ms(),
        })?;
        Ok(Self {
            id,
            root_folder,
            dir,
            conn,
            access: Access::ReadWrite,
            session: Some(Session::new(device.device_id, app.device_name())),
            divergence: None,
            unpublished,
            completions: Default::default(),
            _local_lock: local_lock,
        })
    }

    pub fn id(&self) -> LibraryId {
        self.id
    }

    /// Where the Root Folder is on this device.
    pub fn root_folder(&self) -> &Path {
        &self.root_folder
    }

    /// Whether this device may change the Library, and if not, why.
    pub fn access(&self) -> &Access {
        &self.access
    }

    pub fn is_read_only(&self) -> bool {
        matches!(self.access, Access::ReadOnly(_))
    }

    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }
}

fn configure(conn: &Connection) -> rusqlite::Result<()> {
    let mode: String = conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
    debug_assert_eq!(mode, "wal");
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _dir: tempfile::TempDir,
        app: AppData,
        music: PathBuf,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let app = AppData::at(dir.path().join("app-data"));
        let music = dir.path().join("Music");
        std::fs::create_dir(&music).unwrap();
        Fixture {
            app,
            music: music.canonicalize().unwrap(),
            _dir: dir,
        }
    }

    #[test]
    fn creating_a_library_writes_its_id_and_opens_a_working_copy() {
        let f = fixture();

        let library = Library::create(&f.app, &f.music).unwrap();

        let stored: Vec<u8> = library
            .conn()
            .query_row("SELECT library_id FROM meta", [], |r| r.get(0))
            .unwrap();
        assert_eq!(stored, library.id().0.as_bytes());
        let mode: String = library
            .conn()
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        let label: String = library
            .conn()
            .query_row("SELECT label FROM root_folder", [], |r| r.get(0))
            .unwrap();
        assert_eq!(label, "Music");
        assert!(
            f.app
                .dir()
                .join("libraries")
                .join(library.id().to_string())
                .join("working.db")
                .exists()
        );
        // Nothing is written into the Root Folder until a Snapshot is published.
        assert!(!f.music.join(LIBRARY_FOLDER).exists());
    }

    #[test]
    fn a_created_library_is_remembered_and_reopens() {
        let f = fixture();
        let id = Library::create(&f.app, &f.music).unwrap().id();

        let known = f.app.libraries().unwrap();
        assert_eq!(known.len(), 1);
        assert_eq!(known[0].library_id, id);
        assert_eq!(known[0].root_folder, f.music);

        let Opened::Library(reopened) = Library::open(&f.app, id).unwrap() else {
            panic!("expected the Library to open");
        };
        assert_eq!(reopened.id(), id);
        assert_eq!(reopened.root_folder(), f.music);
    }

    #[test]
    fn two_libraries_are_independent_handles() {
        let f = fixture();
        let other = f.music.parent().unwrap().join("Other");
        std::fs::create_dir(&other).unwrap();

        let a = Library::create(&f.app, &f.music).unwrap();
        let b = Library::create(&f.app, &other).unwrap();

        assert_ne!(a.id(), b.id());
        assert_eq!(f.app.libraries().unwrap().len(), 2);
    }

    #[test]
    fn refuses_a_folder_that_already_holds_a_library() {
        let f = fixture();
        std::fs::create_dir(f.music.join(LIBRARY_FOLDER)).unwrap();
        std::fs::write(f.music.join(LIBRARY_FOLDER).join("library.db"), b"").unwrap();

        assert!(matches!(
            Library::create(&f.app, &f.music),
            Err(LibraryError::AlreadyALibrary(_))
        ));
    }

    #[test]
    fn refuses_to_create_a_second_library_for_the_same_folder() {
        let f = fixture();
        Library::create(&f.app, &f.music).unwrap();

        assert!(matches!(
            Library::create(&f.app, &f.music),
            Err(LibraryError::AlreadyKnown(_))
        ));
    }

    #[test]
    fn opening_an_unknown_library_fails() {
        let f = fixture();
        assert!(matches!(
            Library::open(&f.app, LibraryId::new()),
            Err(LibraryError::Unknown(_))
        ));
    }

    #[test]
    fn a_working_copy_from_a_newer_app_opens_read_only() {
        let f = fixture();
        let library = Library::create(&f.app, &f.music).unwrap();
        let id = library.id();
        library
            .conn()
            .pragma_update(None, "user_version", LATEST_VERSION + 1)
            .unwrap();
        drop(library);

        let Opened::Library(library) = Library::open(&f.app, id).unwrap() else {
            panic!("expected the Library to open");
        };
        assert_eq!(
            library.access(),
            &Access::ReadOnly(ReadOnlyReason::NewerSchema {
                found: LATEST_VERSION + 1
            })
        );
        // Untouched: not migrated, and refuses writes.
        assert_eq!(
            migrations::schema_version(library.conn()).unwrap(),
            LATEST_VERSION + 1
        );
        assert!(
            library
                .conn()
                .execute("UPDATE root_folder SET label = 'x'", [])
                .is_err()
        );
    }

    #[test]
    fn a_second_instance_on_this_machine_is_refused() {
        let f = fixture();
        let library = Library::create(&f.app, &f.music).unwrap();

        assert!(matches!(
            Library::open(&f.app, library.id()),
            Err(LibraryError::OpenOnThisMachine)
        ));
    }

    #[test]
    fn foreign_keys_are_enforced() {
        let f = fixture();
        let library = Library::create(&f.app, &f.music).unwrap();

        let orphan = library.conn().execute(
            "INSERT INTO tag (song_id, field, ord, value) VALUES (999, 'TITLE', 0, 'x')",
            [],
        );

        assert!(orphan.is_err());
    }

    #[test]
    fn record_ids_must_be_16_byte_uuids() {
        let f = fixture();
        let library = Library::create(&f.app, &f.music).unwrap();
        let insert = |id: &[u8]| {
            library.conn().execute(
                "INSERT INTO playlist (id, name, ord) VALUES (?1, 'Mix', 0)",
                [id],
            )
        };

        assert!(insert(Uuid::now_v7().as_bytes()).is_ok());
        assert!(insert(b"short").is_err());
    }

    #[test]
    fn artwork_accepts_images_and_pdfs_only() {
        let f = fixture();
        let library = Library::create(&f.app, &f.music).unwrap();
        let insert = |media_type: &str| {
            library.conn().execute(
                "INSERT INTO artwork (id, root_folder_id, rel_path, kind, media_type)
                 VALUES (?1, 1, 'Album/booklet', 'leaflet', ?2)",
                (Uuid::now_v7().as_bytes(), media_type),
            )
        };

        assert!(insert("image/jpeg").is_ok());
        assert!(insert("application/pdf").is_ok());
        assert!(insert("text/plain").is_err());
        assert!(insert("image/").is_err());
    }
}
