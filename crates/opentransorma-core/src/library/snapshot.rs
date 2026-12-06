//! Publishing the working copy to the Root Folder as a Snapshot, and noticing when the
//! Snapshot has diverged (docs/spec/library-database.md, "Publishing a Snapshot").
//!
//! The Snapshot is never opened as a live database (ADR 0002). It is only ever read
//! with SQLite's `immutable` flag, or copied into app-data first.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use uuid::Uuid;

use super::lease::{LEASE_FILE, Lease, read_lease, write_lease};
use super::migrations::LATEST_VERSION;
use super::{Access, LIBRARY_FOLDER, Library, LibraryError, LibraryId, ReadOnlyReason};
use crate::app_data::now_ms;

/// The Snapshot file inside `.opentransorma/`.
pub const SNAPSHOT_FILE: &str = "library.db";

/// How often the app should call [`Library::publish`] while the Library is open. It
/// does nothing when there are no unpublished changes.
pub const PUBLISH_INTERVAL: Duration = Duration::from_secs(10 * 60);

/// Waits between attempts to rename a file over one that another process (typically
/// the sync client uploading it) holds open. Only Windows refuses such a rename.
const RENAME_RETRY_DELAYS: &[Duration] = if cfg!(windows) {
    &[
        Duration::from_millis(50),
        Duration::from_millis(100),
        Duration::from_millis(200),
        Duration::from_millis(400),
        Duration::from_millis(800),
        Duration::from_millis(1600),
        Duration::from_millis(3200),
        Duration::from_millis(3200),
        Duration::from_millis(3200),
    ]
} else {
    &[]
};

/// The `meta` row of a Library Database, plus its `PRAGMA user_version`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotMeta {
    pub library_id: LibraryId,
    pub generation: i64,
    pub parent_generation: Option<i64>,
    pub writer_device_id: Option<Uuid>,
    /// Unix milliseconds, by the writer's clock.
    pub written_at: Option<i64>,
    pub schema_version: u32,
}

/// One copy of the Snapshot found in `.opentransorma/`: `library.db` itself or a
/// conflicted copy a sync client made of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotFile {
    pub path: PathBuf,
    /// `None` if the file couldn't be read as a Library Database.
    pub meta: Option<SnapshotMeta>,
}

/// The Snapshot isn't the one this device expected: another device published while
/// the lease couldn't stop it, or a sync client made conflicted copies. Publishing stops
/// until the user picks a [`DivergenceChoice`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Divergence {
    /// The generation this device last loaded or published.
    pub expected_generation: i64,
    /// `library.db` (first, if it exists) and every conflicted copy of it.
    pub snapshots: Vec<SnapshotFile>,
}

impl Divergence {
    /// The conflicted copies, without `library.db` itself.
    pub fn conflicted_copies(&self) -> impl Iterator<Item = &SnapshotFile> {
        self.snapshots
            .iter()
            .filter(|s| s.path.file_name().is_some_and(|n| n != SNAPSHOT_FILE))
    }
}

/// The user's answer to a [`Divergence`]. Plays are not part of the choice: they merge
/// losslessly from the per-device event files whichever side is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DivergenceChoice {
    /// Publish this device's working copy over every other copy.
    KeepOurs,
    /// Replace this device's working copy with one of the [`Divergence::snapshots`],
    /// then publish it so it becomes the only copy.
    KeepTheirs(PathBuf),
}

/// What [`Library::publish`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublishOutcome {
    /// A new Snapshot is in place.
    Published { generation: i64 },
    /// Nothing changed since the last publish.
    UpToDate { generation: i64 },
    /// Stopped: the Snapshot isn't the expected one. Ask the user, then call
    /// [`Library::resolve_divergence`].
    Diverged(Divergence),
    /// Stopped: another device took over the lease. The Library is now read-only here.
    LeaseLost(Lease),
}

impl Library {
    /// Publishes the working copy as the Snapshot if there are unpublished changes.
    ///
    /// Call it on close, on suspend or quit, and every [`PUBLISH_INTERVAL`] while the
    /// Library is open. Steps: `VACUUM INTO` a temp file in `.opentransorma/`, switch it
    /// to `journal_mode=DELETE`, `quick_check` and fsync it, re-read the Snapshot's
    /// generation and look for conflicted copies, then rename it over `library.db`.
    /// If the app dies at any point, `library.db` is still the previous Snapshot.
    pub fn publish(&mut self) -> Result<PublishOutcome, LibraryError> {
        if let Some(lost) = self.check_lease()? {
            return Ok(PublishOutcome::LeaseLost(lost));
        }
        self.require_read_write()?;
        if let Some(d) = &self.divergence {
            return Ok(PublishOutcome::Diverged(d.clone()));
        }
        if !self.has_unpublished_changes() {
            return Ok(PublishOutcome::UpToDate {
                generation: self.generation()?,
            });
        }
        self.publish_unchecked(None)
    }

    /// The divergence found on open or by the last publish, if the user hasn't
    /// resolved it yet.
    pub fn divergence(&self) -> Option<&Divergence> {
        self.divergence.as_ref()
    }

    /// Applies the user's answer to a [`Divergence`] and publishes the result, removing
    /// the conflicted copies.
    pub fn resolve_divergence(
        &mut self,
        choice: DivergenceChoice,
    ) -> Result<PublishOutcome, LibraryError> {
        if let Some(lost) = self.check_lease()? {
            return Ok(PublishOutcome::LeaseLost(lost));
        }
        self.require_read_write()?;
        // Look again: more copies may have arrived since the user was asked.
        let current = self.find_snapshots()?;
        let ours = self.generation()?;
        let newest = current
            .iter()
            .filter_map(|s| s.meta.as_ref().map(|m| m.generation))
            .chain([ours])
            .max()
            .unwrap_or(ours);

        if let DivergenceChoice::KeepTheirs(path) = &choice {
            let chosen = current
                .iter()
                .find(|s| &s.path == path)
                .ok_or_else(|| LibraryError::NotASnapshotCopy(path.clone()))?;
            let meta = chosen
                .meta
                .as_ref()
                .ok_or_else(|| LibraryError::DamagedSnapshot(path.clone()))?;
            if meta.library_id != self.id {
                return Err(LibraryError::NotASnapshotCopy(path.clone()));
            }
            if meta.schema_version > LATEST_VERSION {
                return Err(super::MigrationError::NewerSchema {
                    found: meta.schema_version,
                }
                .into());
            }
            let incoming = self.dir.join("incoming.db");
            copy_snapshot(path, &incoming)?;
            self.replace_working_copy(&incoming)?;
        }
        // Plays from the side not kept are still in the event files.
        self.fold_plays_logged();
        self.publish_unchecked(Some(newest + 1))
    }

    /// Runs the publish steps. `forced` is the generation to publish as, chosen by the
    /// user resolving a divergence; it skips the divergence check.
    fn publish_unchecked(&mut self, forced: Option<i64>) -> Result<PublishOutcome, LibraryError> {
        let session = self.session.as_ref().ok_or(LibraryError::ReadOnly)?;
        let (device_id, session_id) = (session.device_id, session.session_id);
        let folder = self.root_folder.join(LIBRARY_FOLDER);
        std::fs::create_dir_all(&folder).map_err(|source| LibraryError::Io {
            path: folder.clone(),
            source,
        })?;
        let snapshot = folder.join(SNAPSHOT_FILE);
        let expected = self.generation()?;
        let next = forced.unwrap_or(expected + 1);

        // 1-2. VACUUM INTO a temp file, make it a single-file DELETE-mode database with
        // the new generation, check it and fsync it.
        let tmp = folder.join(format!("{SNAPSHOT_FILE}.tmp-{device_id}-{session_id}"));
        let written_at = now_ms();
        let prepared = prepare_snapshot(&self.conn, &tmp, next, expected, device_id, written_at);
        if let Err(e) = prepared {
            remove_if_exists(&tmp);
            return Err(e);
        }

        // 3. Re-read the Snapshot's generation and look for conflicted copies.
        let snapshots = match self.find_snapshots() {
            Ok(s) => s,
            Err(e) => {
                remove_if_exists(&tmp);
                return Err(e);
            }
        };
        if forced.is_none()
            && let Some(divergence) = self.diverged(expected, &snapshots)
        {
            remove_if_exists(&tmp);
            self.divergence = Some(divergence.clone());
            return Ok(PublishOutcome::Diverged(divergence));
        }

        // 4. Rename it over library.db.
        if let Err(source) = replace_file(&tmp, &snapshot) {
            remove_if_exists(&tmp);
            return Err(LibraryError::SavePending { source });
        }
        sync_dir(&folder);

        // Bookkeeping: only now does the working copy move to the new generation, so a
        // failed publish never makes the next one look diverged.
        self.conn.execute(
            "UPDATE meta SET generation = ?1, parent_generation = ?2,
                             writer_device_id = ?3, written_at = ?4",
            (next, expected, device_id.as_bytes(), written_at),
        )?;
        self.mark_published();
        self.divergence = None;
        for copy in snapshots.iter().filter(|s| s.path != snapshot) {
            remove_if_exists(&copy.path);
        }
        self.write_own_lease(next)?;
        Ok(PublishOutcome::Published { generation: next })
    }

    /// `library.db` (if present) followed by its conflicted copies.
    pub(crate) fn find_snapshots(&self) -> Result<Vec<SnapshotFile>, LibraryError> {
        let folder = self.root_folder.join(LIBRARY_FOLDER);
        let snapshot = folder.join(SNAPSHOT_FILE);
        let mut paths = Vec::new();
        if snapshot.exists() {
            paths.push(snapshot);
        }
        paths.extend(conflicted_copies(&folder, "library", "db")?);
        Ok(paths
            .into_iter()
            .map(|path| {
                let meta = inspect_snapshot(&path, false).ok().flatten();
                SnapshotFile { path, meta }
            })
            .collect())
    }

    /// Compares what is in the Root Folder with the generation this device expects.
    pub(crate) fn diverged(&self, expected: i64, snapshots: &[SnapshotFile]) -> Option<Divergence> {
        let main = snapshots
            .iter()
            .find(|s| s.path.file_name().is_some_and(|n| n == SNAPSHOT_FILE));
        let as_expected = match main {
            // Never published: fine only if this device never published either.
            None => expected == 0,
            Some(SnapshotFile { meta: Some(m), .. }) => {
                m.library_id == self.id && m.generation == expected
            }
            Some(SnapshotFile { meta: None, .. }) => false,
        };
        let conflicted = main.map_or(!snapshots.is_empty(), |_| snapshots.len() > 1);
        (!as_expected || conflicted).then(|| Divergence {
            expected_generation: expected,
            snapshots: snapshots.to_vec(),
        })
    }

    /// Re-reads `lock.json`. Returns the new holder if another session has taken the
    /// lease, and turns this Library read-only.
    pub(crate) fn check_lease(&mut self) -> Result<Option<Lease>, LibraryError> {
        if let Access::ReadOnly(ReadOnlyReason::LeaseLost { holder }) = &self.access {
            return Ok(Some(holder.clone()));
        }
        let Some(session) = &self.session else {
            return Ok(None);
        };
        let path = self.root_folder.join(LIBRARY_FOLDER).join(LEASE_FILE);
        match read_lease(&path)? {
            Some(lease) if lease.session_id != session.session_id => {
                self.access = Access::ReadOnly(ReadOnlyReason::LeaseLost {
                    holder: lease.clone(),
                });
                self.session = None;
                Ok(Some(lease))
            }
            _ => Ok(None),
        }
    }

    /// Writes this session's lease, advancing `heartbeat_seq`.
    pub(crate) fn write_own_lease(&mut self, snapshot_generation: i64) -> Result<(), LibraryError> {
        let folder = self.root_folder.join(LIBRARY_FOLDER);
        let Some(session) = &mut self.session else {
            return Err(LibraryError::ReadOnly);
        };
        session.heartbeat_seq += 1;
        let lease = Lease {
            library_id: self.id,
            device_id: session.device_id,
            device_name: session.device_name.clone(),
            session_id: session.session_id,
            heartbeat_seq: session.heartbeat_seq,
            heartbeat_at: now_ms(),
            lease_seconds: super::lease::LEASE_SECONDS,
            snapshot_generation,
        };
        write_lease(&folder, &lease)?;
        session.lease_written = true;
        Ok(())
    }
}

fn prepare_snapshot(
    working: &Connection,
    tmp: &Path,
    generation: i64,
    parent_generation: i64,
    device_id: Uuid,
    written_at: i64,
) -> Result<(), LibraryError> {
    remove_if_exists(tmp);
    let tmp_str = tmp
        .to_str()
        .ok_or_else(|| LibraryError::UnsupportedPath(tmp.to_owned()))?;
    working.execute("VACUUM INTO ?1", [tmp_str])?;

    let conn = Connection::open(tmp)?;
    // The copy may carry the working copy's WAL mode; the Snapshot must be one file.
    let mode: String =
        conn.pragma_update_and_check(None, "journal_mode", "DELETE", |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("delete") {
        return Err(LibraryError::SnapshotCheckFailed(format!(
            "journal_mode is {mode}"
        )));
    }
    // DELETE is recorded in the file; MEMORY only affects this connection, so the
    // edit below leaves no -journal file in the synced folder.
    conn.pragma_update(None, "journal_mode", "MEMORY")?;
    conn.execute(
        "UPDATE meta SET generation = ?1, parent_generation = ?2,
                         writer_device_id = ?3, written_at = ?4",
        (
            generation,
            parent_generation,
            device_id.as_bytes(),
            written_at,
        ),
    )?;
    let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if check != "ok" {
        return Err(LibraryError::SnapshotCheckFailed(check));
    }
    conn.close().map_err(|(_, e)| e)?;
    // Opened for writing: Windows refuses to flush a file opened read-only.
    std::fs::OpenOptions::new()
        .write(true)
        .open(tmp)
        .and_then(|f| f.sync_all())
        .map_err(|source| LibraryError::Io {
            path: tmp.to_owned(),
            source,
        })
}

/// Reads a Library Database file's `meta` without opening it as a live database (no
/// locks, no journal). `Ok(None)` if the file doesn't exist. With `check`, also runs
/// `quick_check`, which reads the whole file.
pub(crate) fn inspect_snapshot(
    path: &Path,
    check: bool,
) -> Result<Option<SnapshotMeta>, LibraryError> {
    if !path.exists() {
        return Ok(None);
    }
    let damaged = || LibraryError::DamagedSnapshot(path.to_owned());
    let conn = Connection::open_with_flags(
        immutable_uri(path),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| damaged())?;
    if check {
        let result: String = conn
            .query_row("PRAGMA quick_check", [], |r| r.get(0))
            .map_err(|_| damaged())?;
        if result != "ok" {
            return Err(damaged());
        }
    }
    read_meta(&conn)
        .map_err(|_| damaged())?
        .ok_or_else(damaged)
        .map(Some)
}

/// Reads the `meta` row and schema version of an open Library Database.
pub(crate) fn read_meta(conn: &Connection) -> rusqlite::Result<Option<SnapshotMeta>> {
    let schema_version = super::migrations::schema_version(conn)?;
    let row = conn
        .query_row(
            "SELECT library_id, generation, parent_generation, writer_device_id, written_at
             FROM meta",
            [],
            |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, Option<Vec<u8>>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                ))
            },
        )
        .optional()?;
    Ok(
        row.and_then(|(id, generation, parent, writer, written_at)| {
            Some(SnapshotMeta {
                library_id: LibraryId(Uuid::from_slice(&id).ok()?),
                generation,
                parent_generation: parent,
                writer_device_id: writer.and_then(|w| Uuid::from_slice(&w).ok()),
                written_at,
                schema_version,
            })
        }),
    )
}

/// Copies a Snapshot into app-data, which also makes a cloud-only Snapshot download.
pub(crate) fn copy_snapshot(from: &Path, to: &Path) -> Result<(), LibraryError> {
    remove_if_exists(to);
    std::fs::copy(from, to)
        .map(|_| ())
        .map_err(|source| LibraryError::Io {
            path: from.to_owned(),
            source,
        })
}

/// Conflicted copies a sync client made of `<stem>.<ext>` in `folder`:
/// Dropbox `library (… conflicted copy …).db`, OneDrive `library-MACBOOK.db`,
/// Syncthing `library.sync-conflict-….db`, iCloud `library 2.db`.
pub(crate) fn conflicted_copies(
    folder: &Path,
    stem: &str,
    ext: &str,
) -> Result<Vec<PathBuf>, LibraryError> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(LibraryError::Io {
                path: folder.to_owned(),
                source,
            });
        }
    };
    let exact = format!("{stem}.{ext}");
    let suffix = format!(".{ext}");
    let mut found: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name();
            let Some(name) = name.to_str() else {
                return false;
            };
            name != exact
                && name.ends_with(&suffix)
                && name
                    .strip_prefix(stem)
                    .and_then(|rest| rest.chars().next())
                    .is_some_and(|c| matches!(c, ' ' | '-' | '.' | '(' | '_'))
        })
        .map(|e| e.path())
        .collect();
    found.sort();
    Ok(found)
}

/// Renames `from` over `to`, retrying with backoff where the OS refuses to replace a
/// file another process holds open (Windows).
pub(crate) fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    replace_file_with(
        from,
        to,
        RENAME_RETRY_DELAYS,
        |a, b| std::fs::rename(a, b),
        std::thread::sleep,
    )
}

fn replace_file_with(
    from: &Path,
    to: &Path,
    delays: &[Duration],
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
    mut sleep: impl FnMut(Duration),
) -> std::io::Result<()> {
    let mut delays = delays.iter();
    loop {
        match rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(e),
            Err(e) => match delays.next() {
                Some(delay) => {
                    log::debug!("retrying rename over {}: {e}", to.display());
                    sleep(*delay);
                }
                None => return Err(e),
            },
        }
    }
}

/// Makes a rename durable on POSIX. Best effort: some filesystems refuse it.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Err(e) = std::fs::File::open(dir).and_then(|d| d.sync_all()) {
        log::debug!("could not fsync {}: {e}", dir.display());
    }
    #[cfg(not(unix))]
    let _ = dir;
}

pub(crate) fn remove_if_exists(path: &Path) {
    if let Err(e) = std::fs::remove_file(path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!(
            "could not remove {}: {e}",
            path.file_name().unwrap_or_default().display()
        );
    }
}

/// An SQLite URI that opens `path` read-only with no locking and no journal.
fn immutable_uri(path: &Path) -> String {
    let path = path.to_string_lossy();
    // Windows verbatim paths (from canonicalize): \\?\C:\… and \\?\UNC\server\share\…
    let path = if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        path.into_owned()
    };
    let path = path.replace('\\', "/");
    let mut uri = String::from("file:");
    if path.starts_with("//") {
        // UNC paths: file:////server/share/…, so "server" isn't read as the URI authority.
        uri.push_str("//");
    } else if !path.starts_with('/') {
        // Windows drive paths: file:///C:/…
        uri.push_str("///");
    }
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri.push_str("?immutable=1");
    uri
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::io::{Error, ErrorKind};

    use super::*;

    #[test]
    fn finds_each_sync_clients_conflicted_copies_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "library.db",
            "library (Dorian's conflicted copy 2026-12-04).db",
            "library-MACBOOK.db",
            "library.sync-conflict-20261204-101010-ABCDEFG.db",
            "library 2.db",
            "library.db.tmp-a-b",
            "library.db-journal",
            "libraryish.db",
            "lock.json",
        ] {
            std::fs::write(dir.path().join(name), b"").unwrap();
        }

        let names: Vec<_> = conflicted_copies(dir.path(), "library", "db")
            .unwrap()
            .into_iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();

        assert_eq!(
            names,
            [
                "library (Dorian's conflicted copy 2026-12-04).db",
                "library 2.db",
                "library-MACBOOK.db",
                "library.sync-conflict-20261204-101010-ABCDEFG.db",
            ]
        );
        assert!(
            conflicted_copies(&dir.path().join("absent"), "library", "db")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_refused_rename_is_retried_with_backoff() {
        let attempts = Cell::new(0);
        let mut slept = Vec::new();
        let delays = [Duration::from_millis(1), Duration::from_millis(2)];

        let result = replace_file_with(
            Path::new("a"),
            Path::new("b"),
            &delays,
            |_, _| {
                attempts.set(attempts.get() + 1);
                if attempts.get() < 3 {
                    Err(Error::from(ErrorKind::PermissionDenied))
                } else {
                    Ok(())
                }
            },
            |d| slept.push(d),
        );

        assert!(result.is_ok());
        assert_eq!(attempts.get(), 3);
        assert_eq!(slept, delays);
    }

    #[test]
    fn a_rename_that_keeps_failing_gives_up() {
        let attempts = Cell::new(0);
        let result = replace_file_with(
            Path::new("a"),
            Path::new("b"),
            &[Duration::ZERO],
            |_, _| {
                attempts.set(attempts.get() + 1);
                Err(Error::from(ErrorKind::PermissionDenied))
            },
            |_| {},
        );
        assert!(result.is_err());
        assert_eq!(attempts.get(), 2);
    }

    #[test]
    fn immutable_uris_escape_awkward_paths() {
        assert_eq!(
            immutable_uri(Path::new("/Music/A b?#%.db")),
            "file:/Music/A%20b%3F%23%25.db?immutable=1"
        );
        assert_eq!(
            immutable_uri(Path::new(r"C:\Music\library.db")),
            "file:///C:/Music/library.db?immutable=1"
        );
        assert_eq!(
            immutable_uri(Path::new(r"\\?\C:\Music\library.db")),
            "file:///C:/Music/library.db?immutable=1"
        );
        assert_eq!(
            immutable_uri(Path::new(r"\\server\share\library.db")),
            "file:////server/share/library.db?immutable=1"
        );
        assert_eq!(
            immutable_uri(Path::new(r"\\?\UNC\server\share\library.db")),
            "file:////server/share/library.db?immutable=1"
        );
    }
}
