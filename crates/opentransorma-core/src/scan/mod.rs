//! Scanning a Root Folder (docs/spec/scanning.md).
//!
//! [`scan`] is the fast walk: a metadata-only pass that records every audio file as a
//! Song (root-relative path, size, modified time, this device's file ID and the
//! cloud-only flag), matches files that moved to the Songs they belong to (see
//! `matching.rs`) and marks Songs whose file is gone Missing. [`read_tags`] then reads
//! the Tags and audio key of local Songs on background threads that never download.
//! While the Library is open, [`watch`] reports changed paths and [`refresh`] re-checks
//! them without a full walk. [`plan_download`] and [`DownloadJob::read`] are
//! **Download & read**: the scan's one read that downloads cloud-only files, on request.

mod cloud;
mod download;
#[cfg(target_os = "macos")]
mod macos;
mod matching;
mod playlists;
mod read_tags;
mod refresh;
pub mod rules;
mod walk;
pub mod watch;
#[cfg(windows)]
mod windows;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, Transaction, params};
use serde::Serialize;
use uuid::Uuid;

use crate::app_data::now_ms;
use crate::audio_key::{AUDIO_KEY_VERSION, AudioKey, audio_key};
use crate::library::Library;
use matching::{Candidate, Verdict};

#[cfg(test)]
pub(crate) use cloud::downloads_allowed_here;
pub use cloud::{
    DownloadsAllowed, DownloadsForbidden, allow_downloads_on_this_thread,
    forbid_downloads_on_this_thread, is_download_refused,
};
pub use download::{
    DownloadJob, DownloadOutcome, DownloadPlan, DownloadProgress, DownloadReport, DownloadResult,
    plan_download, record_download,
};
pub use playlists::{IMPORTED_FOLDER, ImportedPlaylist, PlaylistImportReport, UnresolvedEntry};
pub(crate) use playlists::{Reimported, keep_mine, read_playlist_file, reimport};
pub(crate) use read_tags::Outcome as ReadOutcome;
pub(crate) use read_tags::record_written;

pub use read_tags::{TagBatch, TagProgress, TagReading, read_tags};
pub use refresh::{Refresh, refresh};
pub use rules::FileKind;
pub(crate) use walk::is_cloud_only;
pub use walk::{FileId, FoundFile, Walk, WalkProblem, walk};

/// The audio or playlist file at `rel_path` as the walk would record it now, by `lstat`
/// alone (nothing is read, so nothing is downloaded); `None` if there is none.
pub(crate) fn look_at(root: &Path, rel_path: &str) -> std::io::Result<Option<FoundFile>> {
    Ok(match walk::stat(root, rel_path)? {
        walk::Stat::File(file) => Some(file),
        _ => None,
    })
}

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("can't list the root folder {path}: {source}")]
    RootFolder {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("the library has no root folder")]
    NoRootFolder,
    #[error("the library is open read-only")]
    ReadOnly,
    #[error("couldn't start the tag readers: {0}")]
    Workers(String),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// What a [`scan`] found and changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    /// Audio files seen in the Root Folder.
    pub audio_files: usize,
    /// Of those, how many are cloud-only.
    pub cloud_only: usize,
    /// Songs created for audio files that matched no Song.
    pub new_songs: usize,
    /// Playlist files seen.
    pub playlist_files: usize,
    /// Songs whose file was found under a new path (moved or renamed). Missing Songs
    /// found again count here too.
    pub moved: usize,
    /// Songs newly marked Missing: their file is gone and no file matched them.
    pub missing: usize,
    /// Files that matched several Songs, left for the Housekeeping Crate to decide
    /// (`unresolved_match`).
    pub unresolved: usize,
    /// New playlist files imported and imported ones found changed on disk.
    pub playlist_import: PlaylistImportReport,
    /// Folders and files the walk couldn't look at. Songs inside them are left as they
    /// were, never marked Missing.
    pub problems: Vec<WalkProblem>,
}

/// Walks the Library's Root Folder, reading metadata only, and records what it finds
/// in the working copy.
///
/// For each audio file, the Song at the same root-relative path is updated (size,
/// modified time, cloud-only flag, `last_seen_at`, this device's file ID). Files at
/// paths no Song has are matched to Songs not seen at theirs (see `scan/matching.rs`); a
/// matched Song keeps its id and takes the new path, and a file matching nothing
/// becomes a new Song with `tags_state = 'pending'`. If a Song's size or modified time
/// changed since its Tags were read, or it was Missing, its Tags are marked `stale`.
///
/// A Song whose file is gone and matched nothing becomes Missing; Songs are never
/// deleted. A file matching several Songs is recorded in `unresolved_match` and those
/// Songs become `unresolved`.
///
/// No cloud-only file is read, so nothing is downloaded. A local file is read (its
/// audio key, at most 256 KiB) only if it matched nothing cheaper and a Song not seen
/// has an audio key to compare. `device_id` is this device's ID from `device.json`.
///
/// New playlist files are then imported as Playlists, and imported ones that changed
/// on disk are flagged (see [`PlaylistImportReport`]). Only local playlist files are
/// read.
pub fn scan(library: &mut Library, device_id: Uuid) -> Result<ScanReport, ScanError> {
    let root = library.root_folder().to_owned();
    // The walk reads no file contents, and audio keys are only read from local files;
    // this makes sure nothing here can download.
    let guard = forbid_downloads_on_this_thread();
    if let Err(e) = &guard {
        log::warn!("couldn't forbid downloads on the scan thread: {e}");
    }
    let walk = walk(&root).map_err(|source| ScanError::RootFolder {
        path: root.clone(),
        source,
    })?;
    let mut key_of = |file: &FoundFile| {
        if file.cloud_only || guard.is_err() {
            return None;
        }
        let path = read_tags::absolute(&root, &file.rel_path);
        audio_key(&path)
            .inspect_err(|e| log::debug!("no audio key for {}: {e}", path.display()))
            .ok()
    };
    let report = record(library, device_id, &walk, now_ms(), &mut key_of);
    drop(guard);
    let mut report = report?;
    // After the Songs are recorded, so new playlist files can point at new Songs.
    report.playlist_import = playlists::import(library, &walk, now_ms())?;
    Ok(report)
}

/// Writes a walk's audio files into the working copy, in one transaction.
fn record(
    library: &mut Library,
    device_id: Uuid,
    walk: &Walk,
    now: i64,
    key_of: &mut dyn FnMut(&FoundFile) -> Option<AudioKey>,
) -> Result<ScanReport, ScanError> {
    let mut report = ScanReport {
        problems: walk.problems.clone(),
        ..ScanReport::default()
    };
    let unseen_folders = unseen_folders(library.root_folder(), &walk.problems);
    let tx = library.conn().unchecked_transaction()?;
    let root_folder_id: i64 = tx
        .query_row("SELECT min(id) FROM root_folder", [], |r| r.get(0))
        .optional()?
        .flatten()
        .ok_or(ScanError::NoRootFolder)?;
    let device = device_id.as_bytes().as_slice();
    let mut seen = HashSet::new();
    let mut left_over = Vec::new();
    {
        // A missing Song that reappears at its path is the same Song, present again.
        // If several Songs share the path, prefer the present one.
        let mut find = tx.prepare_cached(
            "SELECT id, size, mtime FROM song
             WHERE root_folder_id = ?1 AND rel_path = ?2
             ORDER BY status = 'present' DESC, first_seen_at
             LIMIT 1",
        )?;
        for file in &walk.files {
            match file.kind {
                FileKind::Playlist => {
                    report.playlist_files += 1;
                    continue;
                }
                FileKind::Audio => {}
            }
            report.audio_files += 1;
            report.cloud_only += usize::from(file.cloud_only);
            let existing: Option<(Vec<u8>, Option<i64>, Option<i64>)> = find
                .query_row(params![root_folder_id, file.rel_path], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .optional()?;
            match existing {
                Some((id, size, mtime)) => {
                    found_at(&tx, &id, file, (size, mtime), device, now)?;
                    seen.insert(id);
                }
                None => left_over.push(file),
            }
        }
    }

    // Songs not seen at their path may have moved.
    let candidates: Vec<Candidate> = candidates(&tx, root_folder_id, device)?
        .into_iter()
        .filter(|c| !seen.contains(&c.id) && !is_inside(&c.rel_path, &unseen_folders))
        .collect();
    let verdicts = matching::match_files(&left_over, &candidates, key_of);

    // Unresolved matches are worked out afresh on every scan.
    let earlier: Vec<(i64, String)> = tx
        .prepare("SELECT id, rel_path FROM unresolved_match WHERE root_folder_id = ?1")?
        .query_map([root_folder_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    for (id, rel_path) in earlier {
        if !is_inside(&rel_path, &unseen_folders) {
            tx.execute("DELETE FROM unresolved_match WHERE id = ?1", [id])?;
        }
    }

    let mut matched = vec![false; candidates.len()];
    let mut parked = vec![false; candidates.len()];
    {
        let mut insert = tx.prepare_cached(
            "INSERT INTO song (id, root_folder_id, rel_path, status, size, mtime,
                               is_cloud_only, tags_state, first_seen_at, last_seen_at)
             VALUES (?1, ?2, ?3, 'present', ?4, ?5, ?6, 'pending', ?7, ?7)",
        )?;
        let mut unresolved = tx.prepare_cached(
            "INSERT INTO unresolved_match
                 (root_folder_id, rel_path, size, mtime, file_id, candidate_song_ids)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for (file, verdict) in left_over.iter().zip(&verdicts) {
            match verdict {
                Verdict::Moved(c) => {
                    let song = &candidates[*c];
                    found_at(&tx, &song.id, file, (song.size, song.mtime), device, now)?;
                    matched[*c] = true;
                    report.moved += 1;
                }
                Verdict::New => {
                    let id = Uuid::now_v7().as_bytes().to_vec();
                    insert.execute(params![
                        id,
                        root_folder_id,
                        file.rel_path,
                        size_of(file),
                        file.mtime_ms,
                        file.cloud_only,
                        now
                    ])?;
                    record_file_id(&tx, &id, file, device)?;
                    report.new_songs += 1;
                }
                Verdict::Unresolved(cs) => {
                    let ids: Vec<String> = cs.iter().map(|&c| hex(&candidates[c].id)).collect();
                    unresolved.execute(params![
                        root_folder_id,
                        file.rel_path,
                        size_of(file),
                        file.mtime_ms,
                        file.file_id.as_ref().map(FileId::as_bytes),
                        serde_json::to_string(&ids).unwrap_or_default(),
                    ])?;
                    for &c in cs {
                        parked[c] = true;
                    }
                    report.unresolved += 1;
                }
            }
        }

        // Songs no file matched: parked while a file that may be theirs is unresolved,
        // otherwise Missing. Never deleted.
        let mut set_status =
            tx.prepare_cached("UPDATE song SET status = ?2 WHERE id = ?1 AND status <> ?2")?;
        for (c, song) in candidates.iter().enumerate() {
            if matched[c] {
                continue;
            }
            let status = if parked[c] { "unresolved" } else { "missing" };
            let changed = set_status.execute(params![song.id, status])?;
            report.missing += usize::from(changed > 0 && status == "missing");
        }
    }
    // Songs first seen after the first scan are New in the Housekeeping Crate.
    crate::housekeeping::note_first_scan(&tx, now)?;
    tx.commit()?;
    Ok(report)
}

/// Records a file the app itself just put in the Root Folder (Import, docs/spec/import.md)
/// as a Song, then its Tags as the tag readers would (`outcome`, from reading that
/// copy): a new Song, or with `replaces`, the file of that Song, which keeps its id, so
/// its Plays, Playlist entries and Recording links. Returns the Song's id.
///
/// A Song already at `rel_path` (the watcher's scan got there first) is that Song.
pub(crate) fn record_imported(
    library: &Library,
    device_id: Uuid,
    rel_path: &str,
    replaces: Option<&[u8]>,
    outcome: read_tags::Outcome,
) -> Result<Vec<u8>, ScanError> {
    let root = library.root_folder().to_owned();
    let file = match walk::stat(&root, rel_path) {
        Ok(walk::Stat::File(file)) if file.kind == FileKind::Audio => file,
        Ok(_) => {
            return Err(ScanError::RootFolder {
                path: read_tags::absolute(&root, rel_path),
                source: std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "the copy isn't an audio file in the root folder",
                ),
            });
        }
        Err(source) => {
            return Err(ScanError::RootFolder {
                path: read_tags::absolute(&root, rel_path),
                source,
            });
        }
    };
    let now = now_ms();
    let device = device_id.as_bytes().as_slice();
    let tx = library.conn().unchecked_transaction()?;
    let root_folder_id: i64 = tx
        .query_row("SELECT min(id) FROM root_folder", [], |r| r.get(0))
        .optional()?
        .flatten()
        .ok_or(ScanError::NoRootFolder)?;
    let at_path: Option<Vec<u8>> = tx
        .query_row(
            "SELECT id FROM song WHERE root_folder_id = ?1 AND rel_path = ?2
             ORDER BY status = 'present' DESC, first_seen_at LIMIT 1",
            params![root_folder_id, rel_path],
            |r| r.get(0),
        )
        .optional()?;
    let id = match replaces.map(<[u8]>::to_vec).or(at_path) {
        Some(id) => {
            let old: (Option<i64>, Option<i64>) =
                tx.query_row("SELECT size, mtime FROM song WHERE id = ?1", [&id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
            found_at(&tx, &id, &file, old, device, now)?;
            id
        }
        None => {
            let id = Uuid::now_v7().as_bytes().to_vec();
            tx.execute(
                "INSERT INTO song (id, root_folder_id, rel_path, status, size, mtime,
                                   is_cloud_only, tags_state, first_seen_at, last_seen_at)
                 VALUES (?1, ?2, ?3, 'present', ?4, ?5, ?6, 'pending', ?7, ?7)",
                params![
                    id,
                    root_folder_id,
                    file.rel_path,
                    size_of(&file),
                    file.mtime_ms,
                    file.cloud_only,
                    now
                ],
            )?;
            record_file_id(&tx, &id, &file, device)?;
            id
        }
    };
    tx.commit()?;
    let job = read_tags::Job {
        song_id: id.clone(),
        path: read_tags::absolute(&root, rel_path),
        size: Some(size_of(&file)),
        mtime: Some(file.mtime_ms),
    };
    read_tags::record(library, &[(job, outcome)])?;
    Ok(id)
}

/// Reads one local file as the tag readers do: its Tags, whether the player can decode
/// it, and its audio key. Downloads are allowed unless the calling thread forbids them.
pub(crate) fn read_one(path: &Path) -> read_tags::Outcome {
    use read_tags::FileReader;
    read_tags::LocalFiles.read(path)
}

fn size_of(file: &FoundFile) -> i64 {
    i64::try_from(file.size).unwrap_or(i64::MAX)
}

/// Records that Song `id`'s file is `file`: its path, size, modified time and this
/// device's file ID. A Song that was Missing or unresolved is present again. If the
/// file changed since (`old` size and modified time), or the Song was gone, its Tags
/// are read again.
fn found_at(
    tx: &Transaction<'_>,
    id: &[u8],
    file: &FoundFile,
    old: (Option<i64>, Option<i64>),
    device: &[u8],
    now: i64,
) -> rusqlite::Result<()> {
    let size = size_of(file);
    let changed = old != (Some(size), Some(file.mtime_ms));
    tx.prepare_cached(
        "UPDATE song SET
             rel_path = ?7, size = ?2, mtime = ?3, is_cloud_only = ?4, last_seen_at = ?5,
             status = CASE WHEN status IN ('missing', 'unresolved') THEN 'present'
                           ELSE status END,
             tags_state = CASE WHEN (?6 OR status IN ('missing', 'unresolved'))
                                    AND tags_state = 'read' THEN 'stale'
                               ELSE tags_state END,
             -- A changed file's loudness is measured again.
             loudness_lufs = CASE WHEN ?6 THEN NULL ELSE loudness_lufs END,
             true_peak = CASE WHEN ?6 THEN NULL ELSE true_peak END
         WHERE id = ?1",
    )?
    .execute(params![
        id,
        size,
        file.mtime_ms,
        file.cloud_only,
        now,
        changed,
        file.rel_path
    ])?;
    record_file_id(tx, id, file, device)
}

/// One file ID per Song per device. A file ID now at this path belongs to this Song,
/// even if another Song had it before (the file moved, or the OS reused it).
fn record_file_id(
    tx: &Transaction<'_>,
    id: &[u8],
    file: &FoundFile,
    device: &[u8],
) -> rusqlite::Result<()> {
    let Some(file_id) = &file.file_id else {
        return Ok(());
    };
    tx.prepare_cached(
        "DELETE FROM song_file_id WHERE song_id = ?1 AND device_id = ?2 AND file_id <> ?3",
    )?
    .execute(params![id, device, file_id.as_bytes()])?;
    tx.prepare_cached(
        "INSERT INTO song_file_id (song_id, device_id, file_id) VALUES (?1, ?2, ?3)
         ON CONFLICT (device_id, file_id) DO UPDATE SET song_id = excluded.song_id",
    )?
    .execute(params![id, device, file_id.as_bytes()])?;
    Ok(())
}

/// Every Song of the Root Folder that could be matched to a file, with this device's
/// file ID for it.
fn candidates(
    tx: &Transaction<'_>,
    root_folder_id: i64,
    device: &[u8],
) -> rusqlite::Result<Vec<Candidate>> {
    let mut stmt = tx.prepare(
        "SELECT s.id, s.rel_path, s.size, s.mtime,
                CASE WHEN s.audio_key_version = ?3 THEN s.audio_key END, f.file_id
         FROM song s
         LEFT JOIN song_file_id f ON f.song_id = s.id AND f.device_id = ?2
         WHERE s.root_folder_id = ?1
           AND s.status IN ('present', 'missing', 'unresolved', 'unimportable')",
    )?;
    stmt.query_map(params![root_folder_id, device, AUDIO_KEY_VERSION], |r| {
        Ok(Candidate {
            id: r.get(0)?,
            rel_path: r.get(1)?,
            size: r.get(2)?,
            mtime: r.get(3)?,
            audio_key: r
                .get::<_, Option<Vec<u8>>>(4)?
                .and_then(|k| AudioKey::from_slice(&k)),
            file_id: r.get(5)?,
        })
    })?
    .collect()
}

/// The root-relative paths of the folders (and files) the walk couldn't look at.
/// `Some("")` stands for the whole Root Folder.
fn unseen_folders(root: &Path, problems: &[WalkProblem]) -> Vec<String> {
    problems
        .iter()
        .map(|p| match p.path.strip_prefix(root) {
            Ok(rel) => rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
            // Outside the Root Folder can't happen; be safe and treat it as all of it.
            Err(_) => String::new(),
        })
        .collect()
}

/// True if `rel_path` is `folder` or inside it.
fn is_inside(rel_path: &str, folders: &[String]) -> bool {
    folders.iter().any(|f| {
        f.is_empty()
            || rel_path == f
            || rel_path
                .strip_prefix(f.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_data::AppData;
    use crate::tags::tests::{flac_with_serato, mp3_with_serato, tone};
    use walk::tests::touch;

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

    #[derive(Debug, PartialEq)]
    struct Row {
        rel_path: String,
        status: String,
        size: i64,
        mtime: i64,
        is_cloud_only: bool,
        tags_state: String,
    }

    fn songs(library: &Library) -> Vec<Row> {
        let mut stmt = library
            .conn()
            .prepare(
                "SELECT rel_path, status, size, mtime, is_cloud_only, tags_state
                 FROM song ORDER BY rel_path",
            )
            .unwrap();
        stmt.query_map([], |r| {
            Ok(Row {
                rel_path: r.get(0)?,
                status: r.get(1)?,
                size: r.get(2)?,
                mtime: r.get(3)?,
                is_cloud_only: r.get(4)?,
                tags_state: r.get(5)?,
            })
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    }

    fn song_id(library: &Library, rel_path: &str) -> Vec<u8> {
        library
            .conn()
            .query_row("SELECT id FROM song WHERE rel_path = ?1", [rel_path], |r| {
                r.get(0)
            })
            .unwrap()
    }

    fn set_mtime(path: &std::path::Path, ms: u64) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms))
            .unwrap();
    }

    #[test]
    fn a_first_scan_creates_pending_songs_for_audio_files_only() {
        let mut f = fixture();
        touch(&f.music, "Artist/Album/01 Song.mp3");
        touch(&f.music, "Artist/Album/cover.jpg");
        touch(&f.music, "Mix.m3u");
        touch(&f.music, ".hidden/secret.flac");
        set_mtime(&f.music.join("Artist/Album/01 Song.mp3"), 1_700_000_000_000);

        let report = scan(&mut f.library, f.device).unwrap();

        assert_eq!(
            songs(&f.library),
            [Row {
                rel_path: "Artist/Album/01 Song.mp3".into(),
                status: "present".into(),
                size: 1,
                mtime: 1_700_000_000_000,
                is_cloud_only: false,
                tags_state: "pending".into(),
            }]
        );
        assert_eq!(report.audio_files, 1);
        assert_eq!(report.new_songs, 1);
        assert_eq!(report.playlist_files, 1);
        assert_eq!(report.cloud_only, 0);
        let id = song_id(&f.library, "Artist/Album/01 Song.mp3");
        assert_eq!(id.len(), 16);
        assert_eq!(Uuid::from_slice(&id).unwrap().get_version_num(), 7);
    }

    #[test]
    fn rescanning_keeps_songs_and_updates_size_and_mtime() {
        let mut f = fixture();
        touch(&f.music, "a.flac");
        scan(&mut f.library, f.device).unwrap();
        let id = song_id(&f.library, "a.flac");
        f.library
            .conn()
            .execute(
                "UPDATE song SET tags_state = 'read', loudness_lufs = -9.0, true_peak = 0.5",
                [],
            )
            .unwrap();

        std::fs::write(f.music.join("a.flac"), b"longer").unwrap();
        set_mtime(&f.music.join("a.flac"), 1_800_000_000_000);
        let report = scan(&mut f.library, f.device).unwrap();

        assert_eq!(report.new_songs, 0);
        assert_eq!(song_id(&f.library, "a.flac"), id);
        let rows = songs(&f.library);
        assert_eq!(rows[0].size, 6);
        assert_eq!(rows[0].mtime, 1_800_000_000_000);
        assert_eq!(rows[0].tags_state, "stale");
        let measured: Option<f64> = f
            .library
            .conn()
            .query_row("SELECT loudness_lufs FROM song", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            measured, None,
            "a changed file's loudness is measured again"
        );
    }

    #[test]
    fn unchanged_files_keep_their_read_tags() {
        let mut f = fixture();
        touch(&f.music, "a.flac");
        scan(&mut f.library, f.device).unwrap();
        f.library
            .conn()
            .execute("UPDATE song SET tags_state = 'read'", [])
            .unwrap();

        scan(&mut f.library, f.device).unwrap();

        assert_eq!(songs(&f.library)[0].tags_state, "read");
    }

    #[test]
    fn records_this_devices_file_id() {
        let mut f = fixture();
        touch(&f.music, "a.flac");

        scan(&mut f.library, f.device).unwrap();
        scan(&mut f.library, f.device).unwrap();

        let ids: Vec<(Vec<u8>, Vec<u8>)> = f
            .library
            .conn()
            .prepare("SELECT song_id, device_id FROM song_file_id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            ids,
            [(song_id(&f.library, "a.flac"), f.device.as_bytes().to_vec())]
        );
    }

    #[test]
    fn file_ids_are_kept_per_device() {
        let mut f = fixture();
        touch(&f.music, "a.flac");
        let other_device = Uuid::now_v7();

        scan(&mut f.library, f.device).unwrap();
        scan(&mut f.library, other_device).unwrap();

        let count: i64 = f
            .library
            .conn()
            .query_row("SELECT count(*) FROM song_file_id", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn vanished_files_become_missing_and_are_never_deleted() {
        let mut f = fixture();
        touch(&f.music, "a.flac");
        touch(&f.music, "b.flac");
        scan(&mut f.library, f.device).unwrap();
        let b = song_id(&f.library, "b.flac");
        attach_playlist_and_play(&f.library, &b);

        std::fs::remove_file(f.music.join("b.flac")).unwrap();
        let report = scan(&mut f.library, f.device).unwrap();
        let again = scan(&mut f.library, f.device).unwrap();

        assert_eq!(report.missing, 1);
        assert_eq!(again.missing, 0, "already Missing");
        let rows = songs(&f.library);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].status, "present");
        assert_eq!(rows[1].status, "missing");
        assert_eq!(song_id(&f.library, "b.flac"), b);
        assert_eq!(attachments(&f.library, &b), (1, 1));
    }

    /// Puts the Song in a Playlist and gives it a Play.
    fn attach_playlist_and_play(library: &Library, song: &[u8]) {
        let conn = library.conn();
        let playlist = Uuid::now_v7().as_bytes().to_vec();
        conn.execute(
            "INSERT INTO playlist (id, name, ord) VALUES (?1, 'Mix', 0)",
            [&playlist],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO playlist_entry (playlist_id, ord, song_id) VALUES (?1, 0, ?2)",
            params![playlist, song],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO play (id, song_id, started_at, tz_offset_min, played_ms, duration_ms,
                               device_id)
             VALUES (?1, ?2, 0, 0, 1000, 1000, ?1)",
            params![Uuid::now_v7().as_bytes().as_slice(), song],
        )
        .unwrap();
    }

    /// (Playlist entries, Plays) pointing at the Song.
    fn attachments(library: &Library, song: &[u8]) -> (i64, i64) {
        let conn = library.conn();
        let count = |sql: &str| conn.query_row(sql, [song], |r| r.get(0)).unwrap();
        (
            count("SELECT count(*) FROM playlist_entry WHERE song_id = ?1"),
            count("SELECT count(*) FROM play WHERE song_id = ?1"),
        )
    }

    fn status(library: &Library, id: &[u8]) -> (String, String) {
        library
            .conn()
            .query_row(
                "SELECT rel_path, status FROM song WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    }

    fn song_count(library: &Library) -> i64 {
        library
            .conn()
            .query_row("SELECT count(*) FROM song", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn a_renamed_file_keeps_its_song_by_file_id() {
        let mut f = fixture();
        touch(&f.music, "Old name.mp3");
        scan(&mut f.library, f.device).unwrap();
        let id = song_id(&f.library, "Old name.mp3");
        attach_playlist_and_play(&f.library, &id);

        // Like a rename in Finder: same file, same file ID, new path.
        std::fs::create_dir(f.music.join("Sorted")).unwrap();
        std::fs::rename(
            f.music.join("Old name.mp3"),
            f.music.join("Sorted/New name.mp3"),
        )
        .unwrap();
        let report = scan(&mut f.library, f.device).unwrap();

        assert_eq!((report.moved, report.new_songs, report.missing), (1, 0, 0));
        assert_eq!(
            status(&f.library, &id),
            ("Sorted/New name.mp3".into(), "present".into())
        );
        assert_eq!(song_count(&f.library), 1);
        assert_eq!(attachments(&f.library, &id), (1, 1));
    }

    #[test]
    fn a_moved_copy_keeps_its_song_by_size_mtime_and_extension() {
        let mut f = fixture();
        std::fs::write(f.music.join("a.flac"), b"some audio").unwrap();
        set_mtime(&f.music.join("a.flac"), 1_700_000_000_000);
        scan(&mut f.library, f.device).unwrap();
        let id = song_id(&f.library, "a.flac");
        attach_playlist_and_play(&f.library, &id);

        // A copy elsewhere (a new file ID) with the same size and modified time, as a
        // sync tool or another device leaves it; the original is gone.
        std::fs::write(f.music.join("b.FLAC"), b"other data").unwrap();
        set_mtime(&f.music.join("b.FLAC"), 1_700_000_000_000);
        std::fs::remove_file(f.music.join("a.flac")).unwrap();
        // So the walk can't match by file ID, whatever the OS reuses.
        f.library
            .conn()
            .execute("DELETE FROM song_file_id", [])
            .unwrap();
        let report = scan(&mut f.library, f.device).unwrap();

        assert_eq!((report.moved, report.new_songs), (1, 0));
        assert_eq!(status(&f.library, &id), ("b.FLAC".into(), "present".into()));
        assert_eq!(attachments(&f.library, &id), (1, 1));
    }

    #[test]
    fn a_retagged_and_moved_file_keeps_its_song_by_audio_key() {
        let mut f = fixture();
        tone("tone.flac", &f.music, "Old/a.flac");
        scan(&mut f.library, f.device).unwrap();
        read_tags(&f.library, |_| {}).unwrap();
        let id = song_id(&f.library, "Old/a.flac");
        attach_playlist_and_play(&f.library, &id);

        // Retagged (new size and modified time) and moved, as a new file.
        flac_with_serato(&f.music, "New/b.flac");
        set_mtime(&f.music.join("New/b.flac"), 1_800_000_000_000);
        std::fs::remove_file(f.music.join("Old/a.flac")).unwrap();
        f.library
            .conn()
            .execute("DELETE FROM song_file_id", [])
            .unwrap();
        let report = scan(&mut f.library, f.device).unwrap();

        assert_eq!((report.moved, report.new_songs, report.missing), (1, 0, 0));
        assert_eq!(
            status(&f.library, &id),
            ("New/b.flac".into(), "present".into())
        );
        assert_eq!(songs(&f.library)[0].tags_state, "stale", "read again");
        assert_eq!(attachments(&f.library, &id), (1, 1));
        read_tags(&f.library, |_| {}).unwrap();
        let title: String = f
            .library
            .conn()
            .query_row("SELECT title FROM song WHERE id = ?1", [&id], |r| r.get(0))
            .unwrap();
        assert_eq!(title, "Flac Title");
    }

    #[test]
    fn a_new_file_with_other_audio_is_a_new_song() {
        let mut f = fixture();
        tone("tone.flac", &f.music, "a.flac");
        scan(&mut f.library, f.device).unwrap();
        read_tags(&f.library, |_| {}).unwrap();
        let id = song_id(&f.library, "a.flac");

        std::fs::remove_file(f.music.join("a.flac")).unwrap();
        tone("gapless-a.flac", &f.music, "b.flac");
        let report = scan(&mut f.library, f.device).unwrap();

        assert_eq!((report.moved, report.new_songs, report.missing), (0, 1, 1));
        assert_eq!(status(&f.library, &id), ("a.flac".into(), "missing".into()));
    }

    #[test]
    fn a_missing_song_found_under_another_name_is_present_again() {
        let mut f = fixture();
        tone("tone.ogg", &f.music, "a.ogg");
        scan(&mut f.library, f.device).unwrap();
        read_tags(&f.library, |_| {}).unwrap();
        let id = song_id(&f.library, "a.ogg");
        let parked = f.music.parent().unwrap().join("parked.ogg");
        std::fs::rename(f.music.join("a.ogg"), &parked).unwrap();
        scan(&mut f.library, f.device).unwrap();
        assert_eq!(status(&f.library, &id).1, "missing");

        // Back, as a copy under another name: matched by its audio key.
        std::fs::create_dir(f.music.join("Found")).unwrap();
        std::fs::copy(&parked, f.music.join("Found/again.ogg")).unwrap();
        let report = scan(&mut f.library, f.device).unwrap();

        assert_eq!((report.moved, report.new_songs), (1, 0));
        assert_eq!(
            status(&f.library, &id),
            ("Found/again.ogg".into(), "present".into())
        );
    }

    #[test]
    fn a_file_matching_several_songs_is_unresolved() {
        let mut f = fixture();
        for name in ["a.mp3", "b.mp3"] {
            std::fs::write(f.music.join(name), b"same").unwrap();
            set_mtime(&f.music.join(name), 1_700_000_000_000);
        }
        scan(&mut f.library, f.device).unwrap();
        let (a, b) = (song_id(&f.library, "a.mp3"), song_id(&f.library, "b.mp3"));

        std::fs::remove_file(f.music.join("a.mp3")).unwrap();
        std::fs::remove_file(f.music.join("b.mp3")).unwrap();
        std::fs::write(f.music.join("c.mp3"), b"same").unwrap();
        set_mtime(&f.music.join("c.mp3"), 1_700_000_000_000);
        f.library
            .conn()
            .execute("DELETE FROM song_file_id", [])
            .unwrap();
        let report = scan(&mut f.library, f.device).unwrap();
        let again = scan(&mut f.library, f.device).unwrap();

        assert_eq!(
            (report.unresolved, report.new_songs, report.moved),
            (1, 0, 0)
        );
        assert_eq!(again.unresolved, 1);
        assert_eq!(song_count(&f.library), 2, "no Song for the unresolved file");
        assert_eq!(status(&f.library, &a).1, "unresolved");
        assert_eq!(status(&f.library, &b).1, "unresolved");
        let (rel_path, candidates): (String, String) = f
            .library
            .conn()
            .query_row(
                "SELECT rel_path, candidate_song_ids FROM unresolved_match",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(rel_path, "c.mp3");
        let mut expected = vec![hex(&a), hex(&b)];
        expected.sort();
        let mut found: Vec<String> = serde_json::from_str(&candidates).unwrap();
        found.sort();
        assert_eq!(found, expected);

        // The file goes away: nothing to decide, so both Songs are Missing.
        std::fs::remove_file(f.music.join("c.mp3")).unwrap();
        let report = scan(&mut f.library, f.device).unwrap();
        assert_eq!(report.missing, 2);
        let rows: i64 = f
            .library
            .conn()
            .query_row("SELECT count(*) FROM unresolved_match", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[test]
    fn a_file_the_scan_could_not_key_is_folded_into_its_missing_song_once_read() {
        let mut f = fixture();
        tone("tone.mp3", &f.music, "a.mp3");
        scan(&mut f.library, f.device).unwrap();
        read_tags(&f.library, |_| {}).unwrap();
        let id = song_id(&f.library, "a.mp3");
        attach_playlist_and_play(&f.library, &id);

        // Moved and retagged, and (say) cloud-only during the scan, so not keyed then.
        mp3_with_serato(&f.music, "Moved/b.mp3");
        std::fs::remove_file(f.music.join("a.mp3")).unwrap();
        f.library
            .conn()
            .execute("DELETE FROM song_file_id", [])
            .unwrap();
        let walk = walk(&f.music).unwrap();
        let report = record(&mut f.library, f.device, &walk, now_ms(), &mut |_| None).unwrap();
        assert_eq!((report.new_songs, report.missing), (1, 1));
        let provisional = song_id(&f.library, "Moved/b.mp3");

        read_tags(&f.library, |_| {}).unwrap();

        assert_eq!(song_count(&f.library), 1);
        assert_eq!(
            status(&f.library, &id),
            ("Moved/b.mp3".into(), "present".into())
        );
        assert_eq!(attachments(&f.library, &id), (1, 1));
        assert_ne!(provisional, id);
        let title: String = f
            .library
            .conn()
            .query_row("SELECT title FROM song WHERE id = ?1", [&id], |r| r.get(0))
            .unwrap();
        assert_eq!(title, "Song Title");
        let tags: i64 = f
            .library
            .conn()
            .query_row("SELECT count(*) FROM tag WHERE song_id = ?1", [&id], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(tags > 0);
        // Its Facets and Album come from the Tags it now has.
        let artists: i64 = f
            .library
            .conn()
            .query_row(
                "SELECT count(*) FROM song_facet WHERE song_id = ?1 AND facet = 'artist'",
                [&id],
                |r| r.get(0),
            )
            .unwrap();
        assert!(artists > 0);
    }

    #[test]
    fn songs_in_folders_the_walk_could_not_list_are_not_marked_missing() {
        let mut f = fixture();
        touch(&f.music, "ok.mp3");
        touch(&f.music, "Locked/inside.mp3");
        touch(&f.music, "Locked and more/other.mp3");
        scan(&mut f.library, f.device).unwrap();

        std::fs::remove_dir_all(f.music.join("Locked")).unwrap();
        std::fs::remove_dir_all(f.music.join("Locked and more")).unwrap();
        let mut walk = walk(&f.music).unwrap();
        walk.problems.push(WalkProblem {
            path: f.music.join("Locked"),
            message: "permission denied".into(),
        });
        let report = record(&mut f.library, f.device, &walk, now_ms(), &mut |_| None).unwrap();

        assert_eq!(report.missing, 1);
        let inside = song_id(&f.library, "Locked/inside.mp3");
        assert_eq!(status(&f.library, &inside).1, "present");
        let other = song_id(&f.library, "Locked and more/other.mp3");
        assert_eq!(status(&f.library, &other).1, "missing");
    }

    #[test]
    fn a_new_song_already_in_a_playlist_is_not_folded() {
        let mut f = fixture();
        tone("tone.mp3", &f.music, "a.mp3");
        scan(&mut f.library, f.device).unwrap();
        read_tags(&f.library, |_| {}).unwrap();
        let id = song_id(&f.library, "a.mp3");

        mp3_with_serato(&f.music, "b.mp3");
        std::fs::remove_file(f.music.join("a.mp3")).unwrap();
        f.library
            .conn()
            .execute("DELETE FROM song_file_id", [])
            .unwrap();
        let walk = walk(&f.music).unwrap();
        record(&mut f.library, f.device, &walk, now_ms(), &mut |_| None).unwrap();
        let new = song_id(&f.library, "b.mp3");
        attach_playlist_and_play(&f.library, &new);

        read_tags(&f.library, |_| {}).unwrap();

        assert_eq!(song_count(&f.library), 2);
        assert_eq!(status(&f.library, &id).1, "missing");
    }

    #[test]
    fn a_missing_song_whose_file_returns_is_present_again() {
        let mut f = fixture();
        touch(&f.music, "a.flac");
        scan(&mut f.library, f.device).unwrap();
        f.library
            .conn()
            .execute("UPDATE song SET status = 'missing'", [])
            .unwrap();

        scan(&mut f.library, f.device).unwrap();

        assert_eq!(songs(&f.library)[0].status, "present");
    }

    #[test]
    fn unlistable_subfolders_are_reported_and_the_rest_is_scanned() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut f = fixture();
            touch(&f.music, "ok.mp3");
            touch(&f.music, "Locked/inside.mp3");
            let locked = f.music.join("Locked");
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            if std::fs::read_dir(&locked).is_ok() {
                // Running as root: permissions don't lock anything.
                std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
                return;
            }

            let report = scan(&mut f.library, f.device);
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();

            let report = report.unwrap();
            assert_eq!(report.audio_files, 1);
            assert_eq!(report.problems.len(), 1);
            assert_eq!(report.problems[0].path, locked);
        }
    }

    /// Run with `cargo test -p opentransorma-core --release -- --ignored --nocapture`.
    #[test]
    #[ignore = "creates 100k files; run by hand to measure"]
    fn walks_100k_files_in_seconds() {
        let mut f = fixture();
        for album in 0..1000 {
            let folder = f.music.join(format!("Artist {}/Album {album}", album / 10));
            std::fs::create_dir_all(&folder).unwrap();
            for track in 0..100 {
                std::fs::write(folder.join(format!("{track:02} Track.flac")), b"").unwrap();
            }
        }

        let started = std::time::Instant::now();
        let walk = walk(&f.music).unwrap();
        let walked = started.elapsed();
        let first = scan(&mut f.library, f.device).unwrap();
        let first_scan = started.elapsed() - walked;
        let started = std::time::Instant::now();
        scan(&mut f.library, f.device).unwrap();
        let rescan = started.elapsed();

        println!("walk {walked:?}, first scan {first_scan:?}, rescan {rescan:?}");
        assert_eq!(walk.files.len(), 100_000);
        assert_eq!(first.new_songs, 100_000);
        assert!(walked.as_secs() < 10);
        // The re-check on open: seconds for 100k files.
        assert!(rescan.as_secs() < 10);
    }
}
