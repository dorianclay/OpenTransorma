//! **Download & read** (docs/spec/scanning.md, "Download & read"): the one read that is
//! meant to download a cloud-only file.
//!
//! The Housekeeping Crate's Not read yet items are cloud-only Songs whose Tags no device
//! has read. For the ones the user chose, [`plan_download`] lists the files and their
//! total size (to confirm first). Each [`DownloadJob::read`] then reads one file the way
//! the scan's tag readers do ([`LocalFiles`]: Tags, a decode check, the audio key), but
//! on a thread that allows downloads, so OneDrive or iCloud downloads the whole file
//! first. [`record_download`] records the result exactly as the scan records its own
//! (`read_tags::record`): the `song` columns and tag cache, then Facets, Album, search
//! document and Recording, and the Song is local from then on, so its artwork is read
//! too.
//!
//! Reading needs no Library, so the app reads each file on a worker thread and holds
//! the Library only to plan and to record. One file at a time: each read is a full
//! download, and providers throttle many at once.
//!
//! **Failures don't stop the rest.** A file that downloads but can't be decoded is
//! Unimportable, a Problem, as when the scan finds one. A file that couldn't be read
//! (no network, the provider refused, gone, changed meanwhile) stays Not read yet, and
//! the reason is reported in the run's summary: nothing about it is wrong that the
//! user should fix in the Library, and the next try may well work.

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::OptionalExtension;
use serde::Serialize;

use super::ScanError;
use super::cloud::allow_downloads_on_this_thread;
use super::read_tags::{self, FileReader, Job, LocalFiles, Outcome};
use crate::library::Library;
use crate::queue::SongId;

/// Why a cloud-only file the provider wouldn't download stays Not read yet.
const NOT_DOWNLOADED: &str = "The cloud provider didn't download it";
/// Why a file that changed between planning and recording stays Not read yet.
const CHANGED: &str = "It changed while it was being read; the next scan reads it";

/// The Songs Download & read will read, in path order, and their total size.
#[derive(Debug)]
pub struct DownloadPlan {
    pub jobs: Vec<DownloadJob>,
    /// What will be downloaded, for the confirmation.
    pub bytes: u64,
}

/// One cloud-only Song to download and read.
#[derive(Debug)]
pub struct DownloadJob {
    pub song: SongId,
    pub rel_path: String,
    /// The file's size as the scan last saw it.
    pub size: u64,
    job: Job,
}

/// What reading one file gave, to hand to [`record_download`].
#[derive(Debug)]
pub struct DownloadOutcome(Outcome);

/// How one Song's Download & read went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum DownloadResult {
    /// Its Tags are read and recorded: it is in every view now.
    Read,
    /// It downloaded but can't be decoded: a Problem in the Housekeeping Crate.
    Unimportable { reason: String },
    /// Still Not read yet, for this reason.
    NotRead { reason: String },
}

/// One Song's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadReport {
    pub song: SongId,
    pub rel_path: String,
    pub result: DownloadResult,
}

/// How far a Download & read has got. Serialised for the Crate's progress line.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub total: usize,
    /// Finished, whatever the outcome.
    pub done: usize,
    pub read: usize,
    pub unimportable: usize,
    /// Left Not read yet, with their reasons.
    pub not_read: Vec<DownloadReport>,
    pub total_bytes: u64,
    /// The sizes of the files finished so far.
    pub done_bytes: u64,
    /// Stopped before every file was read.
    pub cancelled: bool,
}

impl DownloadProgress {
    pub fn new(plan: &DownloadPlan) -> Self {
        Self {
            total: plan.jobs.len(),
            total_bytes: plan.bytes,
            ..Self::default()
        }
    }

    /// Counts one finished file.
    pub fn add(&mut self, job: &DownloadJob, report: DownloadReport) {
        self.done += 1;
        self.done_bytes += job.size;
        match report.result {
            DownloadResult::Read => self.read += 1,
            DownloadResult::Unimportable { .. } => self.unimportable += 1,
            DownloadResult::NotRead { .. } => self.not_read.push(report),
        }
    }
}

/// The chosen Songs that are Not read yet (present, cloud-only, Tags `pending`), in
/// path order, with their total size. Others in `songs` are left out. Refuses a
/// read-only Library: the Tags read couldn't be recorded.
pub fn plan_download(library: &Library, songs: &[SongId]) -> Result<DownloadPlan, ScanError> {
    if library.is_read_only() {
        return Err(ScanError::ReadOnly);
    }
    let root = library.root_folder();
    let mut stmt = library.conn().prepare(
        "SELECT rel_path, size, mtime FROM song
         WHERE id = ?1 AND status = 'present' AND is_cloud_only AND tags_state = 'pending'",
    )?;
    let mut seen = HashSet::new();
    let mut jobs = Vec::new();
    for &song in songs {
        if !seen.insert(song) {
            continue;
        }
        let id = song.0.as_bytes().to_vec();
        let row: Option<(String, Option<i64>, Option<i64>)> = stmt
            .query_row([&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        let Some((rel_path, size, mtime)) = row else {
            continue;
        };
        jobs.push(DownloadJob {
            song,
            size: size.and_then(|s| u64::try_from(s).ok()).unwrap_or(0),
            job: Job {
                song_id: id,
                path: read_tags::absolute(root, &rel_path),
                size,
                mtime,
            },
            rel_path,
        });
    }
    jobs.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    let bytes = jobs.iter().map(|j| j.size).sum();
    Ok(DownloadPlan { jobs, bytes })
}

impl DownloadJob {
    /// The file's absolute path.
    pub fn path(&self) -> &Path {
        &self.job.path
    }

    /// Reads the file, downloading it if it is cloud-only: blocks until the provider
    /// has downloaded all of it. Doesn't need the Library; call [`record_download`]
    /// with the result. Never call it on the Library thread.
    pub fn read(&self) -> DownloadOutcome {
        self.read_with(&LocalFiles)
    }

    pub(crate) fn read_with(&self, reader: &dyn FileReader) -> DownloadOutcome {
        let _allowed = allow_downloads_on_this_thread()
            .inspect_err(|e| log::warn!("couldn't allow downloads on this thread: {e}"));
        DownloadOutcome(reader.read(&self.job.path))
    }
}

/// Records what reading `job`'s file gave, as the scan records its own reads, and says
/// how it went. Recorded only if the Song is still the file that was planned (same size
/// and modified time, still present); otherwise it stays Not read yet.
pub fn record_download(
    library: &Library,
    job: &DownloadJob,
    outcome: DownloadOutcome,
) -> Result<DownloadReport, ScanError> {
    if library.is_read_only() {
        return Err(ScanError::ReadOnly);
    }
    let result = match &outcome.0 {
        Outcome::Deferred => DownloadResult::NotRead {
            reason: NOT_DOWNLOADED.into(),
        },
        Outcome::Failed(e) => DownloadResult::NotRead {
            reason: e.to_string(),
        },
        Outcome::Read(..) => DownloadResult::Read,
        Outcome::Unimportable { reason, .. } => DownloadResult::Unimportable {
            reason: reason.detail.clone(),
        },
    };
    read_tags::record(library, &[(job.job.clone(), outcome.0)])?;
    let result = match result {
        DownloadResult::NotRead { .. } => result,
        _ => {
            let state: Option<String> = library
                .conn()
                .query_row(
                    "SELECT tags_state FROM song WHERE id = ?1",
                    [&job.job.song_id],
                    |r| r.get(0),
                )
                .optional()?;
            match state.as_deref() {
                // Gone: its audio was a Missing Song's, which took its Tags.
                Some("read") | None => result,
                Some(_) => DownloadResult::NotRead {
                    reason: CHANGED.into(),
                },
            }
        }
    };
    Ok(DownloadReport {
        song: job.song,
        rel_path: job.rel_path.clone(),
        result,
    })
}

impl DownloadPlan {
    /// Reads every file in turn with the Library held, recording each as it goes and
    /// calling `on_progress` after each. Stops before the next file once `stop` is set.
    /// The app instead reads each file off the Library thread; this is the same loop.
    pub fn run(
        self,
        library: &Library,
        stop: &AtomicBool,
        on_progress: impl FnMut(&DownloadProgress),
    ) -> Result<DownloadProgress, ScanError> {
        self.run_with(library, &LocalFiles, stop, on_progress)
    }

    pub(crate) fn run_with(
        self,
        library: &Library,
        reader: &dyn FileReader,
        stop: &AtomicBool,
        mut on_progress: impl FnMut(&DownloadProgress),
    ) -> Result<DownloadProgress, ScanError> {
        let mut progress = DownloadProgress::new(&self);
        for job in &self.jobs {
            if stop.load(Ordering::Relaxed) {
                progress.cancelled = true;
                break;
            }
            let outcome = job.read_with(reader);
            let report = record_download(library, job, outcome)?;
            progress.add(job, report);
            on_progress(&progress);
        }
        Ok(progress)
    }
}

#[cfg(test)]
mod tests;
