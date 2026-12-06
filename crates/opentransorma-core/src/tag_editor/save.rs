//! Writing one Song's share of a save, and recording what happened.

use std::path::PathBuf;

use serde::Serialize;

use super::patch::{self, Work};
use super::{EditorError, MISSING, SavePlan, front_cover, store_failed_edit};
use crate::audio_key::AudioKey;
use crate::housekeeping;
use crate::library::{Library, LibraryId};
use crate::queue::SongId;
use crate::scan::{allow_downloads_on_this_thread, forbid_downloads_on_this_thread};
use crate::tags::write::{CoverEdit, FieldEdit, TagEdit, WriteError, write_tags};
use crate::tags::{FileTags, ReadError, read_file};

/// Why a cloud-only file isn't written without the user's go-ahead.
const CLOUD_ONLY: &str = "Cloud-only: it wasn't downloaded, so it wasn't written";

/// A field the user changed that also changed on disk since the editor showed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    /// The editor's name for the field.
    pub field: String,
    /// What the file holds now.
    pub on_disk: Vec<String>,
    /// What the editor showed.
    pub shown: Vec<String>,
    /// What the save would write.
    pub mine: Vec<String>,
}

/// What happened to one Song.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SongResult {
    Saved,
    /// The file already held what the edit asked for.
    Unchanged,
    /// Not written, on purpose (Missing, cloud-only without the go-ahead).
    Skipped {
        reason: String,
    },
    /// Not written: the user must say which values win.
    Conflict {
        conflicts: Vec<Conflict>,
    },
    /// The write guard or the file refused; the Song is in the Housekeeping Crate.
    Failed {
        reason: String,
    },
}

/// One Song of a save, ready to be written without the Library.
#[derive(Debug, Clone)]
pub struct SongJob {
    pub song: SongId,
    pub rel_path: String,
    pub title: Option<String>,
    pub(super) root: PathBuf,
    pub(super) path: PathBuf,
    pub(super) blocked: Option<String>,
    pub(super) cloud_only: bool,
    pub(super) work: Work,
    /// The `write_failure` this retries.
    pub(super) retry_of: Option<i64>,
}

/// What [`SongJob::write`] did, for [`record`].
#[derive(Debug)]
pub struct Outcome {
    pub result: SongResult,
    done: Option<Box<Done>>,
}

#[derive(Debug)]
struct Done {
    after: FileTags,
    key: AudioKey,
    undo: TagEdit,
}

impl Outcome {
    /// What a successful write left in the file: its Tags and audio key.
    pub(crate) fn written(&self) -> Option<(&FileTags, AudioKey)> {
        self.done.as_ref().map(|d| (&d.after, d.key))
    }

    fn of(result: SongResult) -> Self {
        Self { result, done: None }
    }

    fn skipped(reason: &str) -> Self {
        Self::of(SongResult::Skipped {
            reason: reason.to_owned(),
        })
    }

    fn failed(reason: impl ToString) -> Self {
        Self::of(SongResult::Failed {
            reason: reason.to_string(),
        })
    }
}

impl SongJob {
    /// Whether the edit replaces or removes the front cover.
    pub fn edits_cover(&self) -> bool {
        self.work.cover.is_some()
    }

    /// Whether the Song's file is cloud-only, as last seen by the scan.
    pub fn is_cloud_only(&self) -> bool {
        self.cloud_only
    }

    /// Re-reads the file, patches it and writes it through the write guard. Doesn't
    /// need the Library; call [`record`] with the result. Unless `allow_downloads`,
    /// a cloud-only file is skipped and the write runs with downloads forbidden.
    pub fn write(&self, allow_downloads: bool) -> Outcome {
        if let Some(reason) = &self.blocked {
            return Outcome::skipped(reason);
        }
        // Cloud-only as the scan last saw it, or as the file is now: either way, only
        // with the user's go-ahead.
        if self.cloud_only && !allow_downloads {
            return Outcome::skipped(CLOUD_ONLY);
        }
        match crate::scan::look_at(&self.root, &self.rel_path) {
            Ok(Some(file)) if file.cloud_only && !allow_downloads => {
                return Outcome::skipped(CLOUD_ONLY);
            }
            Ok(Some(_)) => {}
            Ok(None) => return Outcome::skipped(MISSING),
            Err(e) => return Outcome::failed(e),
        }
        // With the go-ahead, marked as a read that may download, as Download & read is.
        let _may_download = allow_downloads.then(allow_downloads_on_this_thread);
        let _no_downloads = if allow_downloads {
            None
        } else {
            match forbid_downloads_on_this_thread() {
                Ok(guard) => Some(guard),
                Err(e) => {
                    return Outcome::failed(format!(
                        "couldn't make sure the file isn't downloaded: {e}"
                    ));
                }
            }
        };
        let disk = match read_file(&self.path) {
            Ok(tags) => tags,
            Err(ReadError::CloudOnly) => return Outcome::skipped(CLOUD_ONLY),
            Err(e) => return Outcome::failed(WriteError::from(e)),
        };
        let edit = match patch::patch(&self.work, &disk) {
            Ok(edit) => edit,
            Err(conflicts) => return Outcome::of(SongResult::Conflict { conflicts }),
        };
        if edit.is_empty() {
            return Outcome::of(SongResult::Unchanged);
        }
        let cover_before = edit.cover.as_ref().map(|_| front_cover(&self.path));
        match write_tags(&self.path, &edit) {
            Ok(written) => {
                let undo = TagEdit {
                    fields: edit
                        .fields
                        .iter()
                        .map(|f| FieldEdit {
                            field: f.field.clone(),
                            values: written.before.get(&f.field).map(str::to_owned).collect(),
                            expected: Some(
                                written.after.get(&f.field).map(str::to_owned).collect(),
                            ),
                        })
                        .collect(),
                    cover: cover_before.map(|before| match before {
                        Some(bytes) => CoverEdit::Replace(bytes),
                        None => CoverEdit::Remove,
                    }),
                };
                Outcome {
                    result: SongResult::Saved,
                    done: Some(Box::new(Done {
                        after: written.after,
                        key: written.audio_key,
                        undo,
                    })),
                }
            }
            Err(WriteError::CloudOnly) => Outcome::skipped(CLOUD_ONLY),
            // Changed between the read above and the write's own.
            Err(WriteError::Conflict {
                field,
                on_disk,
                expected,
            }) => {
                let mine = edit
                    .fields
                    .iter()
                    .find(|f| f.field == field)
                    .map(|f| f.values.clone())
                    .unwrap_or_default();
                Outcome::of(SongResult::Conflict {
                    conflicts: vec![Conflict {
                        field: self.work.name(&field),
                        on_disk,
                        shown: expected,
                        mine,
                    }],
                })
            }
            Err(e) => Outcome::failed(e),
        }
    }
}

/// One Song's line in a [`SaveSummary`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SongReport {
    pub song: SongId,
    pub rel_path: String,
    pub title: Option<String>,
    pub result: SongResult,
}

/// What [`record`] did.
#[derive(Debug)]
pub struct Recorded {
    pub report: SongReport,
    /// How to undo the write, if the Song was saved.
    pub undo: Option<(SongId, TagEdit)>,
}

/// Records what writing a Song did. A saved Song's tag cache, Facets, Album, search
/// document and Recording are brought up to date now, its write failures are cleared and
/// it is marked reviewed. A failed write goes to the Housekeeping Crate with the edit it
/// tried (a failed retry replaces the failure it retried).
pub fn record(library: &Library, job: &SongJob, outcome: Outcome) -> Result<Recorded, EditorError> {
    library.require_read_write()?;
    let mut undo = None;
    match (&outcome.result, outcome.done) {
        (SongResult::Saved, Some(done)) => {
            let tx = library.conn().unchecked_transaction()?;
            crate::scan::record_written(
                &tx,
                &job.root,
                job.song.0.as_bytes(),
                &job.rel_path,
                &done.after,
                done.key,
            )?;
            tx.commit()?;
            housekeeping::clear_write_failures(library, job.song)?;
            housekeeping::mark_reviewed(library, &[job.song])?;
            undo = Some((job.song, done.undo));
        }
        (SongResult::Failed { reason }, _) => {
            if let Some(retried) = job.retry_of {
                library
                    .conn()
                    .execute("DELETE FROM write_failure WHERE id = ?1", [retried])?;
            }
            let fields = job.work.fields_tried();
            let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
            let id = housekeeping::record_write_failure(library, job.song, &fields, reason)?;
            store_failed_edit(library.conn(), id, &job.work)?;
        }
        _ => {}
    }
    Ok(Recorded {
        report: SongReport {
            song: job.song,
            rel_path: job.rel_path.clone(),
            title: job.title.clone(),
            result: outcome.result,
        },
        undo,
    })
}

/// How a save went, for "498 saved · 2 failed: *reason*".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSummary {
    pub saved: usize,
    pub unchanged: usize,
    pub skipped: Vec<SongReport>,
    pub conflicts: Vec<SongReport>,
    pub failed: Vec<SongReport>,
}

impl SaveSummary {
    pub fn add(&mut self, report: SongReport) {
        match report.result {
            SongResult::Saved => self.saved += 1,
            SongResult::Unchanged => self.unchanged += 1,
            SongResult::Skipped { .. } => self.skipped.push(report),
            SongResult::Conflict { .. } => self.conflicts.push(report),
            SongResult::Failed { .. } => self.failed.push(report),
        }
    }
}

/// How to undo the last edit: the previous values of every Song it saved.
#[derive(Debug, Clone)]
pub struct UndoEdit {
    pub library: LibraryId,
    pub songs: Vec<(SongId, TagEdit)>,
}

impl UndoEdit {
    pub fn new(library: LibraryId) -> Self {
        Self {
            library,
            songs: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
    }
}

impl SavePlan {
    /// Writes every Song in turn with the Library held, recording each as it goes.
    /// The app instead writes each file off the Library thread (see
    /// [`SongJob::write`]); this is the same loop.
    pub fn run(self, library: &Library) -> Result<(SaveSummary, UndoEdit), EditorError> {
        let mut summary = SaveSummary::default();
        let mut undo = UndoEdit::new(library.id());
        for job in &self.jobs {
            let outcome = job.write(self.allow_downloads);
            let recorded = record(library, job, outcome)?;
            undo.songs.extend(recorded.undo);
            summary.add(recorded.report);
        }
        Ok((summary, undo))
    }
}
