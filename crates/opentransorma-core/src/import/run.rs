//! Importing staged files into the Root Folder, in three steps so that no file is
//! copied or read while the Library is held:
//!
//! 1. [`plan_import`] (with the Library): refuses a read-only Library, settles where each
//!    file goes and what happens to duplicates.
//! 2. [`ImportJob::copy`] (without it): copies the file under a name nothing has (or
//!    converts it, #135), moves a replaced Song's old file to the Trash, and reads the
//!    copy.
//! 3. [`record_import`] (with the Library): records the copy as a Song.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use uuid::Uuid;

use super::{ImportError, Staging, duplicates};
use crate::convert::{self, Format};
use crate::housekeeping;
use crate::library::Library;
use crate::library::songs::{absolute_path, relative_path};
use crate::queue::SongId;
use crate::scan::rules;
use crate::scan::{ReadOutcome, read_one, record_imported};
use crate::tags::UnimportableCause;

/// A staged file left out of an Import, and why. It stays staged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Skipped {
    pub file: Uuid,
    pub name: String,
    pub reason: String,
}

/// The files to copy, and those left out.
#[derive(Debug)]
pub struct ImportPlan {
    pub jobs: Vec<ImportJob>,
    pub skipped: Vec<Skipped>,
}

/// One file to copy into the Root Folder.
#[derive(Debug, Clone)]
pub struct ImportJob {
    pub file: Uuid,
    pub name: String,
    root: PathBuf,
    /// What is copied: the staged copy, else the original.
    source: PathBuf,
    original: Option<PathBuf>,
    /// Where it should go, root-relative; a number is added to the name if that is taken.
    rel_path: String,
    /// The Song whose audio it has and whose place it takes, and that Song's path.
    replaces: Option<(SongId, String)>,
    /// The format it is converted to, if any, and how.
    convert_to: Option<Format>,
    settings: convert::Settings,
    /// Every Song's path, lower-cased: a name a Song (even a Missing one) has isn't used.
    taken: Arc<HashSet<String>>,
}

/// What copying one file gave, for [`record_import`].
#[derive(Debug)]
pub struct Copied(Result<CopiedFile, Stopped>);

/// Why a file wasn't copied.
#[derive(Debug)]
enum Stopped {
    Failed(String),
    /// The Import was cancelled while it was being converted.
    Cancelled,
}

impl From<String> for Stopped {
    fn from(reason: String) -> Self {
        Self::Failed(reason)
    }
}

#[derive(Debug)]
struct CopiedFile {
    rel_path: String,
    outcome: ReadOutcome,
    replaces: Option<SongId>,
    note: Option<String>,
}

/// A file now in the Library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub file: Uuid,
    pub name: String,
    /// Where the copy is, root-relative.
    pub rel_path: String,
    pub song: SongId,
    /// It took the place of a Song with the same audio.
    pub replaced: bool,
    /// Something the user should know (a replaced file kept because it couldn't go to
    /// the Trash, what converting it changed).
    pub note: Option<String>,
    /// The format it was converted to (`FLAC`, `AAC`, `ALAC`), if it was.
    pub converted: Option<String>,
    /// Its original, which the user may move to the Trash now.
    pub original: Option<PathBuf>,
}

/// How one file's Import went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ImportResult {
    Imported(Imported),
    /// Nothing was added to the Library; the file stays staged.
    Failed {
        file: Uuid,
        name: String,
        reason: String,
    },
    /// The Import was cancelled before this file was done; it stays staged.
    Cancelled {
        file: Uuid,
        name: String,
    },
}

/// What an Import did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub imported: Vec<Imported>,
    pub skipped: Vec<Skipped>,
    pub failed: Vec<Skipped>,
    /// The user cancelled the Import: the files not yet done stay staged.
    pub cancelled: bool,
}

impl ImportReport {
    pub fn add(&mut self, result: ImportResult) {
        match result {
            ImportResult::Imported(imported) => self.imported.push(imported),
            ImportResult::Failed { file, name, reason } => {
                self.failed.push(Skipped { file, name, reason });
            }
            ImportResult::Cancelled { file, name } => {
                self.cancelled = true;
                self.skipped.push(Skipped {
                    file,
                    name,
                    reason: CANCELLED.to_owned(),
                });
            }
        }
    }

    /// Records that the Import was cancelled before `job` began.
    pub fn cancelled(&mut self, job: &ImportJob) {
        self.add(ImportResult::Cancelled {
            file: job.file,
            name: job.name.clone(),
        });
    }
}

const CANCELLED: &str = "The Import was cancelled before it was done.";

/// Plain words for why a file can't be played.
fn cant_play(cause: UnimportableCause) -> &'static str {
    match cause {
        UnimportableCause::NotAudio => "It isn't an audio file the player can read.",
        UnimportableCause::Empty => "The file is empty.",
        UnimportableCause::Damaged => "The file is damaged.",
        UnimportableCause::Unsupported => "Its audio format isn't supported.",
        UnimportableCause::Protected => "It is copy-protected (DRM).",
    }
}

/// Checks a root-relative path is one the scan would look at: no hidden component and
/// no package on the way.
fn check_visible(rel_path: &str) -> Result<(), ImportError> {
    let parts: Vec<&str> = rel_path.split('/').filter(|p| !p.is_empty()).collect();
    if parts
        .iter()
        .any(|p| rules::is_hidden_name(p) || rules::is_package(p) || *p == "..")
    {
        return Err(ImportError::HiddenFolder(rel_path.to_owned()));
    }
    Ok(())
}

pub(super) fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

/// Every Song's path, lower-cased: a name a Song (even a Missing one) has isn't used.
pub(super) fn taken_paths(library: &Library) -> Result<HashSet<String>, ImportError> {
    Ok(library
        .conn()
        .prepare_cached("SELECT rel_path FROM song")?
        .query_map([], |r| r.get::<_, String>(0))?
        .map(|p| p.map(|p| p.to_lowercase()))
        .collect::<Result<_, _>>()?)
}

/// Plans importing every staged file into `folder` (an absolute path inside the Root
/// Folder; `None` for the Root Folder itself), or into its own `destination`. A
/// read-only Library is refused. Files that can't be played, whose file is gone, or
/// whose audio is in the Library and that the user chose to skip are left out.
pub fn plan_import(
    library: &Library,
    staging: &Staging,
    folder: Option<&Path>,
) -> Result<ImportPlan, ImportError> {
    library.require_read_write()?;
    let root = library.root_folder().to_owned();
    let folder = match folder {
        None => String::new(),
        Some(path) => relative_path(&root, path)
            .ok_or_else(|| ImportError::NotInRootFolder(path.display().to_string()))?,
    };
    check_visible(&folder)?;
    plan_with(library, staging, |file| join(&folder, &file.name))
}

/// Plans importing every staged file where the Library's pattern puts it (see
/// [`super::organize`]), or into its own `destination`; otherwise as [`plan_import`].
pub fn plan_organized_import(
    library: &Library,
    staging: &Staging,
) -> Result<ImportPlan, ImportError> {
    library.require_read_write()?;
    let organizer = staging.organizer(library)?;
    plan_with(library, staging, |file| {
        organizer.destination(&staging.facts(file))
    })
}

/// Plans the Import, each file going to its own `destination`, else to `place(file)`.
fn plan_with(
    library: &Library,
    staging: &Staging,
    place: impl Fn(&super::StagedFile) -> String,
) -> Result<ImportPlan, ImportError> {
    let root = library.root_folder().to_owned();
    let taken = Arc::new(taken_paths(library)?);
    let mut plan = ImportPlan {
        jobs: Vec::new(),
        skipped: Vec::new(),
    };
    for file in staging.files() {
        let skip = |reason: &str| Skipped {
            file: file.id,
            name: file.name.clone(),
            reason: reason.to_owned(),
        };
        if let Some(problem) = &file.read.problem {
            plan.skipped.push(skip(&format!(
                "Can't be played. {}",
                cant_play(problem.cause)
            )));
            continue;
        }
        let Some(source) = staging
            .source(file)
            .filter(|p| std::fs::symlink_metadata(p).is_ok())
        else {
            plan.skipped
                .push(skip("Its original can no longer be found."));
            continue;
        };
        let mut replaces = None;
        if let Some(first) = duplicates(library, file.read.audio_key.as_deref())?.first() {
            match file.duplicate {
                super::Duplicate::Skip => {
                    plan.skipped.push(skip("Already in your library."));
                    continue;
                }
                super::Duplicate::Replace => {
                    replaces = Some((first.id, first.rel_path.clone()));
                }
                super::Duplicate::KeepBoth => {}
            }
        }
        let convert_to = match staging.store_as(file) {
            Ok(format) => format,
            Err(reason) => {
                plan.skipped.push(skip(&reason));
                continue;
            }
        };
        let mut rel_path = match &file.destination {
            Some(destination) => destination.trim_matches('/').to_owned(),
            None => place(file),
        };
        if let Some(format) = convert_to {
            rel_path = with_extension(&rel_path, format.extension());
        }
        check_visible(&rel_path)?;
        plan.jobs.push(ImportJob {
            file: file.id,
            name: file.name.clone(),
            root: root.clone(),
            source,
            original: file.original.clone(),
            rel_path,
            replaces,
            convert_to,
            settings: staging.conversion().settings(),
            taken: Arc::clone(&taken),
        });
    }
    Ok(plan)
}

/// `rel_path` with its file's extension replaced by `ext` (added if it has none).
pub(super) fn with_extension(rel_path: &str, ext: &str) -> String {
    let (folder, name) = rel_path.rsplit_once('/').unwrap_or(("", rel_path));
    let stem = match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    };
    join(folder, &format!("{stem}.{ext}"))
}

/// `Name.mp3`, then `Name (2).mp3`, `Name (3).mp3`…
pub(super) fn numbered(name: &str, n: usize) -> String {
    if n <= 1 {
        return name.to_owned();
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem} ({n}).{ext}"),
        _ => format!("{name} ({n})"),
    }
}

/// Puts `tmp` at `dest` unless something is there already (then `AlreadyExists`, and
/// `tmp` stays). A hard link can't replace a file, so it is tried first; where the file
/// system has none, a rename after checking `dest` is free.
fn place(tmp: &Path, dest: &Path) -> io::Result<()> {
    match std::fs::hard_link(tmp, dest) {
        Ok(()) => {
            let _ = std::fs::remove_file(tmp);
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        Err(_) => {
            if std::fs::symlink_metadata(dest).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            std::fs::rename(tmp, dest)
        }
    }
}

impl ImportJob {
    /// Where it should go, root-relative.
    pub fn rel_path(&self) -> &str {
        &self.rel_path
    }

    /// The format it is converted to (`FLAC`, `AAC`, `ALAC`), if it is.
    pub fn converts_to(&self) -> Option<&'static str> {
        self.convert_to.map(Format::name)
    }

    /// Copies the file into the Root Folder, under a name no file and no Song has (never
    /// over an existing file), and reads the copy as the tag readers would. For
    /// **Replace**, the replaced Song's old file is then moved to the Trash with `trash`;
    /// if it can't be, both are kept. Never call it while holding the Library.
    pub fn copy(&self, trash: &dyn Fn(&Path) -> io::Result<()>) -> Copied {
        self.copy_with(trash, convert::Control::default())
    }

    /// [`ImportJob::copy`], converting the file first if it is to be converted (with
    /// `control` to cancel and hear progress).
    pub fn copy_with(
        &self,
        trash: &dyn Fn(&Path) -> io::Result<()>,
        control: convert::Control<'_>,
    ) -> Copied {
        Copied(self.copy_inner(trash, control))
    }

    fn copy_inner(
        &self,
        trash: &dyn Fn(&Path) -> io::Result<()>,
        control: convert::Control<'_>,
    ) -> Result<CopiedFile, Stopped> {
        let (folder, name) = self
            .rel_path
            .rsplit_once('/')
            .unwrap_or(("", self.rel_path.as_str()));
        let dir = absolute_path(&self.root, folder);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // Copied under a hidden name first, which the scan and the watcher ignore, so the
        // file appears under its own name only once it is complete.
        let tmp = dir.join(format!(".opentransorma-import-{}.tmp", Uuid::now_v7()));
        let mut note = None;
        match self.convert_to {
            None => super::copy_contents(&self.source, &tmp)
                .map_err(|e| format!("Couldn't copy {}: {e}", self.source.display()))?,
            Some(format) => {
                // The converted file is written beside where it goes, under the hidden
                // name, Tags and cover included; the source is only read.
                match convert::convert(&self.source, &tmp, format, self.settings, control) {
                    Ok(converted) => {
                        note = (!converted.notes.is_empty()).then(|| converted.notes.join(" "));
                    }
                    Err(convert::ConvertError::Cancelled) => return Err(Stopped::Cancelled),
                    Err(e) => {
                        return Err(
                            format!("Couldn't convert it to {}: {e}.", format.name()).into()
                        );
                    }
                }
            }
        }
        let mut rel_path = None;
        for n in 1..10_000 {
            let candidate = join(folder, &numbered(name, n));
            if self.taken.contains(&candidate.to_lowercase()) {
                continue;
            }
            match place(&tmp, &absolute_path(&self.root, &candidate)) {
                Ok(()) => {
                    rel_path = Some(candidate);
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(format!("Couldn't put the copy in {}: {e}", dir.display()).into());
                }
            }
        }
        let Some(mut rel_path) = rel_path else {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("Every name like {name} is taken in that folder.").into());
        };

        let mut replaces = None;
        if let Some((song, old_rel)) = &self.replaces {
            let old = absolute_path(&self.root, old_rel);
            let old_there = std::fs::symlink_metadata(&old).is_ok();
            match old_there.then(|| trash(&old)) {
                Some(Err(e)) => {
                    let kept =
                        format!("Kept both: the old file couldn't be moved to the Trash ({e}).");
                    note = Some(match note {
                        Some(converted) => format!("{kept} {converted}"),
                        None => kept,
                    });
                }
                trashed => {
                    replaces = Some(*song);
                    // The new copy takes the old file's name if it had to take another.
                    if trashed.is_some()
                        && rel_path.to_lowercase() != old_rel.to_lowercase()
                        && self.rel_path.to_lowercase() == old_rel.to_lowercase()
                        && place(
                            &absolute_path(&self.root, &rel_path),
                            &absolute_path(&self.root, old_rel),
                        )
                        .is_ok()
                    {
                        rel_path = old_rel.clone();
                    }
                }
            }
        }
        let outcome = read_one(&absolute_path(&self.root, &rel_path));
        Ok(CopiedFile {
            rel_path,
            outcome,
            replaces,
            note,
        })
    }
}

/// Records a copied file as a Song (a new one, or the replaced Song, which keeps its
/// id): its Tags, Facets, Album, search document and Recording, as a scan would. It is
/// marked reviewed, since it was prepared on the Import page.
pub fn record_import(
    library: &Library,
    device_id: Uuid,
    job: &ImportJob,
    copied: Copied,
) -> Result<ImportResult, ImportError> {
    let copied = match copied.0 {
        Ok(copied) => copied,
        Err(Stopped::Failed(reason)) => {
            return Ok(ImportResult::Failed {
                file: job.file,
                name: job.name.clone(),
                reason,
            });
        }
        Err(Stopped::Cancelled) => {
            return Ok(ImportResult::Cancelled {
                file: job.file,
                name: job.name.clone(),
            });
        }
    };
    library.require_read_write()?;
    let replaced = copied.replaces.map(|s| s.0.as_bytes().to_vec());
    let id = record_imported(
        library,
        device_id,
        &copied.rel_path,
        replaced.as_deref(),
        copied.outcome,
    )?;
    let song = SongId(Uuid::from_slice(&id).map_err(|_| ImportError::NotStaged)?);
    housekeeping::mark_reviewed(library, &[song])?;
    Ok(ImportResult::Imported(Imported {
        file: job.file,
        name: job.name.clone(),
        rel_path: copied.rel_path,
        song,
        replaced: copied.replaces.is_some(),
        note: copied.note,
        converted: job.converts_to().map(str::to_owned),
        original: job.original.clone(),
    }))
}

/// The whole Import in one go, on the calling thread: plan, copy and record every file,
/// taking each imported one out of staging. The app runs the steps itself, so the
/// Library isn't held while files are copied.
pub fn run_import(
    library: &Library,
    device_id: Uuid,
    staging: &mut Staging,
    folder: Option<&Path>,
    trash: &dyn Fn(&Path) -> io::Result<()>,
) -> Result<ImportReport, ImportError> {
    let plan = plan_import(library, staging, folder)?;
    let mut report = ImportReport {
        skipped: plan.skipped,
        ..ImportReport::default()
    };
    for job in &plan.jobs {
        let result = record_import(library, device_id, job, job.copy(trash))?;
        if let ImportResult::Imported(imported) = &result {
            staging.remove(&[imported.file])?;
        }
        report.add(result);
    }
    Ok(report)
}

#[cfg(test)]
pub(super) fn numbered_for_tests(name: &str, n: usize) -> String {
    numbered(name, n)
}
