//! **Download & read** in the Housekeeping Crate's Not read yet section
//! (docs/spec/housekeeping-crate.md; `opentransorma_core::scan::plan_download`).
//!
//! The plan is made on the Library thread; each file is then read (so downloaded) on a
//! blocking worker, one at a time, never on the Library thread, and recorded on the
//! Library thread as soon as it is read. After each file, `download-progress` carries
//! the run's progress, and a read Song is announced with `songs-changed` (naming it, as
//! a tag save does, so every view showing it reads it again and drops its cached
//! artwork) and `crate-changed`. One run at a time; **Cancel** stops it before the next
//! file. A read-only Library is refused by the core.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use opentransorma_core::housekeeping;
use opentransorma_core::library::Library;
use opentransorma_core::queue::SongId;
use opentransorma_core::scan::{self, DownloadPlan, DownloadProgress, DownloadResult};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::session::LibraryHandle;
use crate::{Shared, blocking, err};

/// The run under way: its stop flag and how far it has got.
struct Running {
    stop: Arc<AtomicBool>,
    progress: DownloadProgress,
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

fn running() -> std::sync::MutexGuard<'static, Option<Running>> {
    RUNNING.lock().unwrap_or_else(|e| e.into_inner())
}

/// What Download & read would download, for the confirmation.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadSize {
    pub songs: usize,
    pub bytes: u64,
}

/// Plans a run for `songs`, or every active Not read yet Song when `None`.
fn plan(library: &Library, songs: Option<Vec<SongId>>) -> Result<DownloadPlan, String> {
    let songs = match songs {
        Some(songs) => songs,
        None => housekeeping::not_read_yet_songs(library).map_err(err)?,
    };
    scan::plan_download(library, &songs).map_err(err)
}

/// How many of `songs` (or of every Not read yet Song) would be downloaded, and their
/// total size.
#[tauri::command]
pub async fn crate_download_size(
    songs: Option<Vec<SongId>>,
    state: Shared<'_>,
) -> Result<DownloadSize, String> {
    let library = state.library.clone();
    blocking(move || {
        library
            .with_library(move |l| {
                Ok(plan(l, songs).map(|p| DownloadSize {
                    songs: p.jobs.len(),
                    bytes: p.bytes,
                }))
            })
            .map_err(err)?
    })
    .await
}

/// **Download & read** for `songs`, or every Not read yet Song when `None`. Answers
/// once every file is done or the run was cancelled.
#[tauri::command]
pub async fn crate_download_and_read(
    songs: Option<Vec<SongId>>,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<DownloadProgress, String> {
    let library = state.library.clone();
    let stop = Arc::new(AtomicBool::new(false));
    {
        let mut running = running();
        if running.is_some() {
            return Err("Download & read is already under way".into());
        }
        *running = Some(Running {
            stop: Arc::clone(&stop),
            progress: DownloadProgress::default(),
        });
    }
    let result = blocking(move || run(&library, &app, songs, &stop)).await;
    *running() = None;
    result
}

/// Stops the run under way before its next file.
#[tauri::command]
pub fn crate_cancel_download() {
    if let Some(r) = running().as_ref() {
        r.stop.store(true, Ordering::Relaxed);
    }
}

/// The run under way, if any: for a Crate page opened while one runs.
#[tauri::command]
pub fn crate_download_progress() -> Option<DownloadProgress> {
    running().as_ref().map(|r| r.progress.clone())
}

/// The `songs-changed` payload for one Song read: it and its artwork are new.
#[derive(Debug, Serialize)]
struct SongsChanged {
    songs: Vec<SongId>,
    covers: Vec<SongId>,
}

fn run(
    library: &LibraryHandle,
    app: &AppHandle,
    songs: Option<Vec<SongId>>,
    stop: &AtomicBool,
) -> Result<DownloadProgress, String> {
    let (id, plan) = library
        .with_library(move |l| Ok(plan(l, songs).map(|p| (l.id(), p))))
        .map_err(err)??;
    let mut progress = DownloadProgress::new(&plan);
    let report = |progress: &DownloadProgress| {
        if let Some(r) = running().as_mut() {
            r.progress = progress.clone();
        }
        let _ = app.emit("download-progress", progress);
    };
    report(&progress);
    for job in plan.jobs {
        if stop.load(Ordering::Relaxed) {
            progress.cancelled = true;
            break;
        }
        // Downloads: here, on a blocking worker, never on the Library thread.
        let outcome = job.read();
        let (job, recorded) = library
            .with_library(move |l| {
                // Not into another Library opened meanwhile.
                if l.id() != id {
                    return Ok((job, Err("the Library was closed".to_owned())));
                }
                let recorded = scan::record_download(l, &job, outcome).map_err(err);
                Ok((job, recorded))
            })
            .map_err(err)?;
        let recorded = recorded?;
        if !matches!(recorded.result, DownloadResult::NotRead { .. }) {
            let changed = SongsChanged {
                songs: vec![recorded.song],
                covers: vec![recorded.song],
            };
            let _ = app.emit("songs-changed", &changed);
            let _ = app.emit("crate-changed", ());
        }
        progress.add(&job, recorded);
        report(&progress);
    }
    report(&progress);
    Ok(progress)
}
