//! Import (docs/spec/import.md): files from outside the Root Folder are **staged**,
//! prepared (Tags edited, looked up online, duplicates decided) and only then copied into
//! the Root Folder, where they become Songs.
//!
//! **Staging never touches the user's files.** Each Library has its own staging area in
//! this device's app-data folder (`import/<library-id>/`): `staged.json` lists the staged
//! files, and `files/` holds the app's own copies. A staged file is read where it is
//! (its *original*) until the user first edits it (in the tag editor, or by accepting an
//! online suggestion): it is then copied into `files/`, and that copy is what every edit
//! is written to, through the tag editor's own write guard, and what Import copies into
//! the Root Folder. The original is only ever read, and is moved to the Trash only when
//! the user asks after a successful Import. Staging survives a restart of the app.
//!
//! **Import** ([`plan_import`], [`ImportJob::copy`], [`record_import`]) copies each file
//! into the Root Folder under a name no file or Song has (`Name (2).mp3`…), never over an
//! existing file, reads the copy as the tag readers read a scanned file, and records it
//! as a Song (Facets, Albums, search, Recordings). A file whose audio is already in the
//! Library (same audio key) is a duplicate: skipped unless the user chose **Replace**
//! (the new copy becomes that Song, keeping its id, Plays and Playlist entries, and the
//! old file goes to the Trash) or **Keep both**.
//!
//! **Organizing** ([`organize`]): each file goes where the Library's own pattern (learned
//! from its Songs, or the user's) puts it, unless the user typed its `destination`, or
//! chose to put everything in one folder.
//!
//! **Converting** (#135): a lossless file can be stored as FLAC, AAC or ALAC instead
//! ([`crate::convert`]): as chosen for the file (`convert_to`), else, for uncompressed
//! files (WAV, AIFF), as the page's default says ([`Conversion`]: FLAC unless the user
//! picks another). The conversion runs at Import, into the new file in the Root Folder,
//! whose name (organized, typed or not) takes the new format's extension; the original
//! is only read.

pub mod organize;
mod run;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::app_data::{AppData, AppDataError, now_ms, read_json, write_json_atomic};
use crate::audio_key::{AUDIO_KEY_VERSION, AudioKey};
use crate::convert::{self, Format};
use crate::fold::fold;
use crate::housekeeping::{self, GapFacts};
use crate::library::songs::{self, SongRow};
use crate::library::{Library, LibraryError, LibraryId};
use crate::lookup::store::{Seen, group_of, loaded};
use crate::lookup::{Field, Group, SongOutcome, Source};
use crate::queue::SongId;
use crate::scan::rules::{self, FileKind};
use crate::scan::{ReadOutcome, ScanError};
use crate::tag_editor::{
    self, EditRequest, EditorError, EditorView, FieldChange, SavePlan, SongJob, SongReport,
    SongResult, StagedTarget,
};
use crate::tags::{FileTags, SongFields, TagValue, UnimportableCause};

pub use run::{
    Copied, ImportJob, ImportPlan, ImportReport, ImportResult, Imported, Skipped, plan_import,
    plan_organized_import, record_import, run_import,
};

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error(
        "the library is open read-only, so nothing can be imported into it until it is open for changes on this device"
    )]
    ReadOnly,
    #[error("{0} isn't inside the library's root folder")]
    NotInRootFolder(String),
    #[error("{0} is a hidden folder or a package, which the library doesn't look in")]
    HiddenFolder(String),
    #[error("that file is no longer staged")]
    NotStaged,
    #[error("its original can no longer be found: {0}")]
    OriginalGone(String),
    #[error("{0:?} isn't a way to store a file (keep, or a format this device converts to)")]
    UnknownFormat(String),
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error(transparent)]
    AppData(#[from] AppDataError),
    #[error(transparent)]
    Library(LibraryError),
    #[error(transparent)]
    Editor(#[from] EditorError),
    #[error(transparent)]
    Scan(#[from] ScanError),
    #[error(transparent)]
    Crate(#[from] housekeeping::CrateError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Pattern(#[from] organize::PatternError),
}

impl From<LibraryError> for ImportError {
    fn from(e: LibraryError) -> Self {
        match e {
            LibraryError::ReadOnly => Self::ReadOnly,
            e => Self::Library(e),
        }
    }
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> ImportError + '_ {
    move |source| ImportError::Io {
        path: path.to_owned(),
        source,
    }
}

/// What to do with a staged file whose audio is already in the Library.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Duplicate {
    /// Don't import it (the default).
    #[default]
    Skip,
    /// Import it in the place of the Song that has the same audio: that Song keeps its
    /// id, Plays and Playlist entries, and its old file goes to the Trash.
    Replace,
    /// Import it as a Song of its own.
    KeepBoth,
}

/// Why a staged file can't be played, as the scan would mark it Unimportable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub cause: UnimportableCause,
    /// The reader's own message.
    pub detail: String,
}

/// What reading a staged file found: its Tags, length, format and audio key.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedRead {
    /// The size and modified time of the file read (the copy once there is one).
    pub size: u64,
    pub mtime_ms: i64,
    /// Every text Tag, in file order: `(field, value)`.
    pub tags: Vec<(String, String)>,
    pub codec: Option<String>,
    pub duration_ms: Option<u64>,
    /// Hex.
    pub audio_key: Option<String>,
    pub problem: Option<Problem>,
    /// The Tags were read leniently (a damaged MP3): the write guard won't write them.
    #[serde(default)]
    pub read_leniently: bool,
}

impl StagedRead {
    fn of(path: &Path, outcome: ReadOutcome) -> Result<Self, io::Error> {
        let meta = std::fs::metadata(path)?;
        let mut read = Self {
            size: meta.len(),
            mtime_ms: meta.modified().map_or(0, system_ms),
            ..Self::default()
        };
        match outcome {
            ReadOutcome::Read(tags, key) => read.set_tags(&tags, key),
            ReadOutcome::Unimportable { reason, tags } => {
                if let Some(tags) = tags {
                    read.set_tags(&tags, None);
                }
                read.problem = Some(Problem {
                    cause: reason.cause,
                    detail: reason.detail,
                });
            }
            ReadOutcome::Deferred => {
                return Err(io::Error::other(
                    "the file is cloud-only and wasn't downloaded",
                ));
            }
            ReadOutcome::Failed(e) => return Err(e),
        }
        Ok(read)
    }

    fn set_tags(&mut self, tags: &FileTags, key: Option<AudioKey>) {
        self.tags = tags
            .values
            .iter()
            .map(|v| (v.field.clone(), v.value.clone()))
            .collect();
        self.codec = tags.properties.codec.clone();
        self.duration_ms = tags.properties.duration_ms;
        self.read_leniently = tags.read_leniently.is_some();
        self.audio_key = key.map(|k| hex(k.as_bytes()));
    }

    fn file_tags(&self) -> FileTags {
        FileTags {
            values: self
                .tags
                .iter()
                .map(|(field, value)| TagValue {
                    field: field.clone(),
                    value: value.clone(),
                })
                .collect(),
            ..FileTags::default()
        }
    }

    fn fields(&self) -> SongFields {
        self.file_tags().song_fields()
    }

    fn by_field(&self) -> BTreeMap<String, Vec<String>> {
        let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (field, value) in &self.tags {
            map.entry(field.clone()).or_default().push(value.clone());
        }
        map
    }

    fn first(&self, field: &str) -> Option<String> {
        self.tags
            .iter()
            .filter(|(f, _)| f == field)
            .map(|(_, v)| v.trim())
            .find(|v| !v.is_empty())
            .map(str::to_owned)
    }
}

fn system_ms(t: std::time::SystemTime) -> i64 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    text.len()
        .is_multiple_of(2)
        .then(|| {
            (0..text.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
                .collect()
        })
        .flatten()
}

/// A value online lookup found for a staged file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedSuggestion {
    pub field: Field,
    /// What the file held when it was found.
    pub current: Vec<String>,
    /// For `COVER`, the image's SHA-256 in this device's lookup cache.
    pub suggested: Vec<String>,
    pub source: Source,
    pub release_title: String,
    pub confidence: f64,
    pub media_type: Option<String>,
}

/// One staged file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedFile {
    pub id: Uuid,
    /// Where it was dropped or picked from. `None` when only its contents came (a drop
    /// the system gave no path for): the staging copy is then all there is.
    pub original: Option<PathBuf>,
    /// Its file name, as it will be named in the Root Folder.
    pub name: String,
    /// The app's own copy in the staging folder (`files/<copy>`), once it was edited.
    pub copy: Option<String>,
    pub added_at: i64,
    pub read: StagedRead,
    #[serde(default)]
    pub duplicate: Duplicate,
    /// Where in the Root Folder it goes (root-relative, file name included), when
    /// something chose a place for it (#134). `None`: the folder picked for the Import.
    #[serde(default)]
    pub destination: Option<String>,
    /// How to store it on Import (#135): [`KEEP`] (copied as it is) or a format to
    /// convert it to (`flac`, `aac`, `alac`). `None`: the page's default for
    /// uncompressed files ([`Conversion`]); other files are kept.
    #[serde(default)]
    pub convert_to: Option<String>,
    #[serde(default)]
    pub suggestions: Vec<StagedSuggestion>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Manifest {
    #[serde(default)]
    files: Vec<StagedFile>,
    #[serde(default)]
    conversion: Conversion,
    /// Kept as-is, so an older app never drops a newer app's data.
    #[serde(flatten)]
    other: serde_json::Map<String, serde_json::Value>,
}

/// `convert_to` for a file copied as it is.
pub const KEEP: &str = "keep";

/// The Import page's conversion settings, kept with the staged files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversion {
    /// How uncompressed files (WAV, AIFF) are stored unless chosen per file: [`KEEP`]
    /// or a format. FLAC, the suggestion, unless the user picks another.
    #[serde(default = "Conversion::suggested")]
    pub uncompressed: String,
    /// AAC's bit rate, in kbps.
    #[serde(default = "Conversion::default_kbps")]
    pub aac_kbps: u32,
}

impl Conversion {
    fn suggested() -> String {
        Format::Flac.id().to_owned()
    }

    fn default_kbps() -> u32 {
        convert::AAC_DEFAULT_KBPS
    }

    /// The converter's settings.
    pub fn settings(&self) -> convert::Settings {
        convert::Settings {
            aac_kbps: self.aac_kbps,
        }
    }
}

impl Default for Conversion {
    fn default() -> Self {
        Self {
            uncompressed: Self::suggested(),
            aac_kbps: Self::default_kbps(),
        }
    }
}

/// Checks a way to store a file: [`KEEP`] or a format this device converts to.
fn check_store_as(choice: &str) -> Result<(), ImportError> {
    match Format::parse(choice) {
        _ if choice == KEEP => Ok(()),
        Some(format) if format.is_available() => Ok(()),
        _ => Err(ImportError::UnknownFormat(choice.to_owned())),
    }
}

const MANIFEST: &str = "staged.json";
const COPIES: &str = "files";

/// The files staged for Import into one Library, kept in this device's app-data folder.
#[derive(Debug)]
pub struct Staging {
    dir: PathBuf,
    library: LibraryId,
    manifest: Manifest,
    /// The Library's pattern, learned once (it takes a moment on a large Library).
    learned: OnceLock<organize::Learned>,
}

/// What [`Staging::add_paths`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddReport {
    /// The ids of the files staged.
    pub added: Vec<Uuid>,
    /// Already staged.
    pub already: usize,
    /// Already inside the Root Folder: the Library has them (or the next scan will).
    pub in_root_folder: usize,
    /// Not audio files the Library can hold (by extension).
    pub not_audio: usize,
    /// Couldn't be read (gone, no permission…), with why.
    pub failed: Vec<AddFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddFailure {
    pub path: PathBuf,
    pub reason: String,
}

/// Audio files found under the dropped or picked paths.
#[derive(Debug, Default)]
struct Collected {
    files: Vec<PathBuf>,
    in_root_folder: usize,
    not_audio: usize,
    failed: Vec<AddFailure>,
}

/// Every audio file in `paths`, folders searched to any depth (hidden files and
/// folders, packages and symbolic links skipped, as the scan skips them), in order.
fn collect_audio(paths: &[PathBuf], root: &Path) -> Collected {
    let mut out = Collected::default();
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_owned());
    let mut stack: Vec<(PathBuf, bool)> = paths.iter().rev().map(|p| (p.clone(), true)).collect();
    while let Some((path, top)) = stack.pop() {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) => {
                out.failed.push(AddFailure {
                    path,
                    reason: e.to_string(),
                });
                continue;
            }
        };
        // What the user dropped is taken even if hidden; inside folders, the scan's rules.
        if !top && rules::is_hidden_name(&name) {
            continue;
        }
        if std::fs::canonicalize(&path).is_ok_and(|p| p.starts_with(&root)) {
            out.in_root_folder += 1;
            continue;
        }
        if meta.is_dir() {
            if !top && rules::is_package(&name) {
                continue;
            }
            match std::fs::read_dir(&path) {
                Ok(entries) => {
                    let mut children: Vec<PathBuf> =
                        entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
                    children.sort();
                    stack.extend(children.into_iter().rev().map(|p| (p, false)));
                }
                Err(e) => out.failed.push(AddFailure {
                    path,
                    reason: e.to_string(),
                }),
            }
        } else if meta.is_file() || (top && meta.file_type().is_symlink()) {
            if rules::classify_file(&name) == Some(FileKind::Audio) {
                out.files.push(path);
            } else {
                out.not_audio += 1;
            }
        }
    }
    out
}

/// Audio files found and read for staging, by [`read_paths`].
#[derive(Debug, Default)]
pub struct ReadFiles {
    files: Vec<(PathBuf, StagedRead)>,
    report: AddReport,
}

/// Finds the audio files in `paths` (folders searched to any depth) and reads each one,
/// on a few threads, leaving out those inside the Root Folder `root` and those in
/// `staged`. Only reads.
pub fn read_paths(paths: &[PathBuf], root: &Path, staged: &HashSet<PathBuf>) -> ReadFiles {
    let collected = collect_audio(paths, root);
    let mut out = ReadFiles {
        report: AddReport {
            in_root_folder: collected.in_root_folder,
            not_audio: collected.not_audio,
            failed: collected.failed,
            ..AddReport::default()
        },
        ..ReadFiles::default()
    };
    let mut seen = HashSet::new();
    let new: Vec<PathBuf> = collected
        .files
        .into_iter()
        .filter(|p| {
            let fresh = !staged.contains(p) && seen.insert(p.clone());
            out.report.already += usize::from(!fresh);
            fresh
        })
        .collect();
    for (path, read) in new.iter().zip(read_all(&new)) {
        match read {
            Ok(read) => out.files.push((path.clone(), read)),
            Err(e) => out.report.failed.push(AddFailure {
                path: path.clone(),
                reason: e.to_string(),
            }),
        }
    }
    out
}

/// Reads files on a few threads at once, keeping their order.
fn read_all(paths: &[PathBuf]) -> Vec<Result<StagedRead, io::Error>> {
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(1, 4)
        .min(paths.len().max(1));
    let chunk = paths.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let handles: Vec<_> = paths
            .chunks(chunk)
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .map(|p| StagedRead::of(p, crate::scan::read_one(p)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| {
                h.join()
                    .unwrap_or_else(|_| vec![Err(io::Error::other("the reader stopped"))])
            })
            .collect()
    })
}

/// A file name that is valid on every system the Library may travel to: no folder
/// separators, control characters or characters Windows refuses.
pub(crate) fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned
        .trim()
        .trim_end_matches(['.', ' '])
        .trim_start_matches('.');
    if trimmed.is_empty() {
        "Imported".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

impl Staging {
    /// The staging area of `library` on this device, as it was left.
    pub fn open(app: &AppData, library: LibraryId) -> Result<Self, ImportError> {
        let dir = app.dir().join("import").join(library.to_string());
        let manifest = read_json(&dir.join(MANIFEST))?.unwrap_or_default();
        Ok(Self {
            dir,
            library,
            manifest,
            learned: OnceLock::new(),
        })
    }

    pub fn library(&self) -> LibraryId {
        self.library
    }

    pub fn files(&self) -> &[StagedFile] {
        &self.manifest.files
    }

    pub fn is_empty(&self) -> bool {
        self.manifest.files.is_empty()
    }

    fn copies(&self) -> PathBuf {
        self.dir.join(COPIES)
    }

    fn save(&self) -> Result<(), ImportError> {
        Ok(write_json_atomic(&self.dir.join(MANIFEST), &self.manifest)?)
    }

    fn file(&self, id: Uuid) -> Result<&StagedFile, ImportError> {
        self.manifest
            .files
            .iter()
            .find(|f| f.id == id)
            .ok_or(ImportError::NotStaged)
    }

    fn file_mut(&mut self, id: Uuid) -> Result<&mut StagedFile, ImportError> {
        self.manifest
            .files
            .iter_mut()
            .find(|f| f.id == id)
            .ok_or(ImportError::NotStaged)
    }

    /// The file a staged file is read and imported from: its copy once there is one,
    /// else its original.
    pub fn source(&self, file: &StagedFile) -> Option<PathBuf> {
        match (&file.copy, &file.original) {
            (Some(copy), _) => Some(self.copies().join(copy)),
            (None, Some(original)) => Some(original.clone()),
            (None, None) => None,
        }
    }

    /// The originals already staged, for [`read_paths`] to leave out.
    pub fn originals(&self) -> HashSet<PathBuf> {
        self.manifest
            .files
            .iter()
            .filter_map(|f| f.original.clone())
            .collect()
    }

    /// Stages the audio files in `paths` (files, and folders searched to any depth),
    /// reading each one. Files already staged, or inside the Root Folder `root`, are
    /// left out. Nothing is written to them.
    pub fn add_paths(&mut self, paths: &[PathBuf], root: &Path) -> Result<AddReport, ImportError> {
        let read = read_paths(paths, root, &self.originals());
        self.add_read(read)
    }

    /// Stages what [`read_paths`] read (which takes long, so the app runs it without
    /// holding the staging). Files staged meanwhile are left out.
    pub fn add_read(&mut self, read: ReadFiles) -> Result<AddReport, ImportError> {
        let mut report = read.report;
        let staged = self.originals();
        let now = now_ms();
        for (path, read) in read.files {
            if staged.contains(&path) {
                report.already += 1;
                continue;
            }
            let id = Uuid::now_v7();
            let name = safe_name(&path.file_name().unwrap_or_default().to_string_lossy());
            self.manifest.files.push(StagedFile {
                id,
                original: Some(path),
                name,
                copy: None,
                added_at: now,
                read,
                duplicate: Duplicate::default(),
                destination: None,
                convert_to: None,
                suggestions: Vec::new(),
            });
            report.added.push(id);
        }
        if !report.added.is_empty() {
            self.save()?;
        }
        Ok(report)
    }

    /// Stages a file of which only the contents came (a drop the system gave no path
    /// for): they are written to the staging folder, which is then all there is of it.
    pub fn add_contents(&mut self, name: &str, bytes: &[u8]) -> Result<AddReport, ImportError> {
        let name = safe_name(name);
        let mut report = AddReport::default();
        if rules::classify_file(&name) != Some(FileKind::Audio) {
            report.not_audio = 1;
            return Ok(report);
        }
        let id = Uuid::now_v7();
        let copy = format!("{id}.{}", extension(&name));
        let path = self.copies().join(&copy);
        std::fs::create_dir_all(self.copies()).map_err(io_error(&self.copies()))?;
        std::fs::write(&path, bytes).map_err(io_error(&path))?;
        match StagedRead::of(&path, crate::scan::read_one(&path)) {
            Ok(read) => {
                self.manifest.files.push(StagedFile {
                    id,
                    original: None,
                    name,
                    copy: Some(copy),
                    added_at: now_ms(),
                    read,
                    duplicate: Duplicate::default(),
                    destination: None,
                    convert_to: None,
                    suggestions: Vec::new(),
                });
                report.added.push(id);
                self.save()?;
            }
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                report.failed.push(AddFailure {
                    path: PathBuf::from(name),
                    reason: e.to_string(),
                });
            }
        }
        Ok(report)
    }

    /// Takes files out of staging (their copies are deleted; originals are untouched).
    /// Returns how many were staged.
    pub fn remove(&mut self, ids: &[Uuid]) -> Result<usize, ImportError> {
        let before = self.manifest.files.len();
        let (gone, kept): (Vec<StagedFile>, Vec<StagedFile>) =
            std::mem::take(&mut self.manifest.files)
                .into_iter()
                .partition(|f| ids.contains(&f.id));
        self.manifest.files = kept;
        for file in &gone {
            if let Some(copy) = &file.copy {
                let _ = std::fs::remove_file(self.copies().join(copy));
            }
        }
        if before != self.manifest.files.len() {
            self.save()?;
        }
        Ok(before - self.manifest.files.len())
    }

    /// Sets what to do with these files if their audio is already in the Library.
    pub fn set_duplicate(&mut self, ids: &[Uuid], duplicate: Duplicate) -> Result<(), ImportError> {
        for file in &mut self.manifest.files {
            if ids.contains(&file.id) {
                file.duplicate = duplicate;
            }
        }
        self.save()
    }

    /// Sets where in the Root Folder a file goes (root-relative, file name included; its
    /// extension is added if missing, and each name is made valid on every system), or
    /// with `None` where the pattern (or the folder picked for the Import) puts it.
    pub fn set_destination(
        &mut self,
        id: Uuid,
        destination: Option<String>,
    ) -> Result<(), ImportError> {
        let file = self.file_mut(id)?;
        let extension = extension(&file.name);
        file.destination = match destination {
            Some(d) => organize::clean_destination(&d, &extension)?,
            None => None,
        };
        self.save()
    }

    // ---- Organizing --------------------------------------------------------------------

    /// What the Library's Songs say its pattern is (learned once per staging area).
    pub fn learned(&self, library: &Library) -> Result<&organize::Learned, ImportError> {
        if let Some(learned) = self.learned.get() {
            return Ok(learned);
        }
        let learned = organize::learn(library)?;
        Ok(self.learned.get_or_init(|| learned))
    }

    /// Computes each staged file's destination with the Library's pattern: the user's
    /// own if they set one, else the learned one (or the fallback when it isn't clear).
    pub fn organizer(&self, library: &Library) -> Result<organize::Organizer, ImportError> {
        let learned = self.learned(library)?;
        let (pattern, source) = match organize::custom_pattern(library)? {
            Some(p) => (p, organize::PatternSource::Custom),
            None if learned.clear => (learned.pattern.clone(), organize::PatternSource::Learned),
            None => (learned.pattern.clone(), organize::PatternSource::Fallback),
        };
        let facts: Vec<organize::FileFacts> =
            self.manifest.files.iter().map(|f| self.facts(f)).collect();
        Ok(organize::Organizer::new(
            library, pattern, source, learned, &facts,
        )?)
    }

    /// Sets the Library's own pattern (`template`, and the folder compilations go in), or
    /// with `None` goes back to the learned one. A pattern that can't be used is refused.
    pub fn set_pattern(
        &self,
        library: &Library,
        template: Option<&str>,
        compilations: Option<&str>,
    ) -> Result<(), ImportError> {
        let pattern = match template {
            None => None,
            Some(template) => {
                let learned = &self.learned(library)?.pattern;
                let compilations = organize::clean_component(
                    compilations
                        .map(str::trim)
                        .filter(|c| !c.is_empty())
                        .unwrap_or(&learned.compilations),
                    120,
                );
                Some(organize::Pattern {
                    template: template.trim().to_owned(),
                    compilations: if compilations.is_empty() {
                        crate::facets::VARIOUS_ARTISTS.to_owned()
                    } else {
                        compilations
                    },
                    replacements: learned.replacements.clone(),
                })
            }
        };
        organize::set_custom_pattern(library, pattern.as_ref())
    }

    /// Where each staged file would go, in order: its own destination or the pattern's,
    /// with " (2)"… added as Import would when the name is taken (by a file, a Song, or
    /// an earlier staged file). `(path, renamed)`.
    fn planned(
        &self,
        library: &Library,
        organizer: &organize::Organizer,
    ) -> Result<Vec<(String, bool)>, ImportError> {
        let taken = run::taken_paths(library)?;
        let root = library.root_folder();
        let mut claimed = HashSet::new();
        let mut out = Vec::with_capacity(self.manifest.files.len());
        for file in &self.manifest.files {
            let mut wanted = match &file.destination {
                Some(d) => d.clone(),
                None => organizer.destination(&self.facts(file)),
            };
            // As Import names it: a converted file takes its format's extension.
            if let Ok(Some(format)) = self.store_as(file) {
                wanted = run::with_extension(&wanted, format.extension());
            }
            let (folder, name) = wanted.rsplit_once('/').unwrap_or(("", &wanted));
            let mut chosen = wanted.clone();
            for n in 1..10_000 {
                let candidate = run::join(folder, &run::numbered(name, n));
                let key = candidate.to_lowercase();
                if !taken.contains(&key)
                    && !claimed.contains(&key)
                    && std::fs::symlink_metadata(songs::absolute_path(root, &candidate)).is_err()
                {
                    chosen = candidate;
                    break;
                }
            }
            claimed.insert(chosen.to_lowercase());
            let renamed = chosen != wanted;
            out.push((chosen, renamed));
        }
        Ok(out)
    }

    /// Sets how these files are stored on Import (#135): [`KEEP`], a format to convert
    /// them to, or with `None` the page's default.
    pub fn set_convert_to(
        &mut self,
        ids: &[Uuid],
        choice: Option<String>,
    ) -> Result<(), ImportError> {
        if let Some(choice) = &choice {
            check_store_as(choice)?;
        }
        for file in &mut self.manifest.files {
            if ids.contains(&file.id) {
                file.convert_to.clone_from(&choice);
            }
        }
        self.save()
    }

    /// The page's conversion settings.
    pub fn conversion(&self) -> &Conversion {
        &self.manifest.conversion
    }

    /// Sets the page's conversion settings.
    pub fn set_conversion(&mut self, conversion: Conversion) -> Result<(), ImportError> {
        check_store_as(&conversion.uncompressed)?;
        self.manifest.conversion = conversion;
        self.save()
    }

    /// What the pattern needs to know about `file`, with the extension it will have once
    /// imported (its format's, if it is converted).
    pub(crate) fn facts(&self, file: &StagedFile) -> organize::FileFacts {
        let mut facts = facts_of(file);
        if let Ok(Some(format)) = self.store_as(file) {
            format.extension().clone_into(&mut facts.extension);
        }
        facts
    }

    /// What `file` is converted to on Import (`None`: copied as it is), or why it can't
    /// be. The page's default applies only to uncompressed files, and only where this
    /// device offers its format; a choice made for the file itself must be possible.
    pub fn store_as(&self, file: &StagedFile) -> Result<Option<Format>, String> {
        let codec = file.read.codec.as_deref();
        let (choice, chosen) = match file.convert_to.as_deref() {
            Some(choice) => (choice, true),
            None if convert::is_uncompressed(codec) => {
                (self.manifest.conversion.uncompressed.as_str(), false)
            }
            None => return Ok(None),
        };
        if choice == KEEP {
            return Ok(None);
        }
        match Format::parse(choice) {
            Some(f) if convert::targets_for(codec).contains(&f) => Ok(Some(f)),
            // Already in that format.
            Some(f) if Some(f.name()) == codec => Ok(None),
            _ if !chosen => Ok(None),
            Some(f) if !f.is_available() => Err(format!(
                "Converting to {} isn't available on this device.",
                f.name()
            )),
            Some(f) => Err(format!(
                "It can't be converted to {}: only lossless files (WAV, AIFF, FLAC, ALAC) are.",
                f.name()
            )),
            None => Err(format!("{choice:?} isn't a format it can be converted to.")),
        }
    }

    // ---- What the Import page shows ---------------------------------------------------

    /// Every staged file as the Import page shows it, with its Tag gaps (the Library's
    /// checklist) and the Songs that already have its audio.
    pub fn view(&self, library: &Library) -> Result<ImportView, ImportError> {
        let checklist = housekeeping::gap_checklist(library)?;
        let organizer = self.organizer(library)?;
        let planned = self.planned(library, &organizer)?;
        let mut files = Vec::with_capacity(self.manifest.files.len());
        for (file, (planned, renamed)) in self.manifest.files.iter().zip(planned) {
            let mut view = self.file_view(library, &checklist, file)?;
            view.planned = planned;
            view.renamed = renamed;
            files.push(view);
        }
        Ok(ImportView {
            files,
            read_only: library.is_read_only(),
            root_folder: library.root_folder().to_owned(),
            pattern: organizer.view().clone(),
            conversion: self.manifest.conversion.clone(),
            formats: convert::available()
                .into_iter()
                .map(|f| f.id().to_owned())
                .collect(),
            aac_bit_rates: convert::aac_bit_rates().to_vec(),
        })
    }

    fn file_view(
        &self,
        library: &Library,
        checklist: &[String],
        file: &StagedFile,
    ) -> Result<StagedView, ImportError> {
        let read = &file.read;
        let fields = read.fields();
        let values = read.by_field();
        let has_album = fields.album.is_some();
        let gaps = housekeeping::gaps_in(
            checklist,
            &GapFacts {
                rel_path: &file.name,
                title: fields.title.as_deref(),
                year: fields.year,
                has_album,
                is_compilation: fields.is_compilation,
            },
            |field| {
                values
                    .get(field)
                    .is_some_and(|v| v.iter().any(|v| !v.trim().is_empty()))
            },
        );
        let source = self.source(file);
        Ok(StagedView {
            id: file.id,
            name: file.name.clone(),
            original: file.original.clone(),
            original_gone: source
                .as_deref()
                .is_none_or(|p| std::fs::symlink_metadata(p).is_err()),
            edited: file.copy.is_some(),
            title: fields.title.clone(),
            artist: read.first("ARTIST"),
            album: fields.album.clone(),
            duration_ms: read.duration_ms,
            format: read
                .codec
                .clone()
                .unwrap_or_else(|| extension(&file.name).to_ascii_uppercase()),
            gaps,
            loose: !has_album,
            problem: read.problem.clone(),
            read_only_tags: read.read_leniently,
            duplicates: duplicates(library, read.audio_key.as_deref())?,
            duplicate: file.duplicate,
            destination: file.destination.clone(),
            planned: String::new(),
            renamed: false,
            convert_to: file.convert_to.clone(),
            store_as: self
                .store_as(file)
                .ok()
                .flatten()
                .map_or(KEEP, Format::id)
                .to_owned(),
            convert_options: convert::targets_for(read.codec.as_deref())
                .into_iter()
                .map(|f| f.id().to_owned())
                .collect(),
            uncompressed: convert::is_uncompressed(read.codec.as_deref()),
            suggestions: file.suggestions.clone(),
        })
    }

    // ---- Editing staged files ----------------------------------------------------------

    fn target(&self, file: &StagedFile) -> StagedTarget {
        StagedTarget {
            id: SongId(file.id),
            dir: self.copies(),
            file_name: file
                .copy
                .clone()
                .unwrap_or_else(|| format!("{}.{}", file.id, extension(&file.name))),
            title: file.read.fields().title,
            size: i64::try_from(file.read.size).ok(),
            values: file.read.by_field(),
        }
    }

    /// What the tag editor shows for these staged files.
    pub fn editor_view(&self, library: &Library, ids: &[Uuid]) -> Result<EditorView, ImportError> {
        let targets: Vec<StagedTarget> = ids
            .iter()
            .filter_map(|id| self.file(*id).ok())
            .map(|f| self.target(f))
            .collect();
        let mut view = tag_editor::staged_editor_view(library, &targets)?;
        for song in &mut view.songs {
            if let Ok(file) = self.file(song.id.0) {
                song.rel_path = file.name.clone();
            }
        }
        Ok(view)
    }

    /// Gets these files ready to be edited: each gets its own copy in the staging folder
    /// (the original is copied once, and never written). Returns what
    /// [`plan_staged_edit`] needs.
    pub fn prepare_edit(&mut self, ids: &[Uuid]) -> Result<Vec<StagedTarget>, ImportError> {
        let copies = self.copies();
        let mut changed = false;
        for &id in ids {
            let file = self.file_mut(id)?;
            if file.copy.is_some() {
                continue;
            }
            let original = file
                .original
                .clone()
                .ok_or_else(|| ImportError::OriginalGone(file.name.clone()))?;
            let copy = format!("{}.{}", file.id, extension(&file.name));
            std::fs::create_dir_all(&copies).map_err(io_error(&copies))?;
            let dest = copies.join(&copy);
            copy_contents(&original, &dest).map_err(|e| match e.kind() {
                io::ErrorKind::NotFound => {
                    ImportError::OriginalGone(original.display().to_string())
                }
                _ => ImportError::Io {
                    path: original.clone(),
                    source: e,
                },
            })?;
            file.copy = Some(copy);
            changed = true;
        }
        if changed {
            self.save()?;
        }
        Ok(ids
            .iter()
            .filter_map(|id| self.file(*id).ok())
            .map(|f| self.target(f))
            .collect())
    }

    /// Records what writing one staged copy did: the Tags read back from it become the
    /// file's. Returns the report the tag editor's summary shows.
    pub fn record_edit(
        &mut self,
        job: &SongJob,
        outcome: tag_editor::Outcome,
    ) -> Result<SongReport, ImportError> {
        let copies = self.copies();
        let file = self.file_mut(job.song.0)?;
        if let Some((tags, key)) = outcome.written() {
            let path = copies.join(file.copy.as_deref().unwrap_or_default());
            if let Ok(meta) = std::fs::metadata(&path) {
                file.read.size = meta.len();
                file.read.mtime_ms = meta.modified().map_or(0, system_ms);
            }
            file.read.set_tags(tags, Some(key));
            // Suggestions for a field the edit filled are no longer needed.
            let values = file.read.by_field();
            file.suggestions.retain(|s| {
                s.field == Field::Cover
                    || values
                        .get(s.field.as_str())
                        .is_none_or(|v| v.iter().all(|v| v.trim().is_empty()))
            });
        }
        let report = SongReport {
            song: job.song,
            rel_path: file.name.clone(),
            title: file.read.fields().title,
            result: outcome.result.clone(),
        };
        if matches!(report.result, SongResult::Saved) {
            self.save()?;
        }
        Ok(report)
    }

    // ---- Online lookup -----------------------------------------------------------------

    /// The groups to look these staged files up in: the files of one Album together
    /// (same Album and Album Artist, compared folded), every other file alone.
    pub fn lookup_groups(&self, ids: &[Uuid]) -> Vec<Group> {
        let mut albums: Vec<(String, Vec<&StagedFile>)> = Vec::new();
        let mut groups = Vec::new();
        for file in ids.iter().filter_map(|id| self.file(*id).ok()) {
            let fields = file.read.fields();
            match &fields.album {
                Some(album) => {
                    let by = fields
                        .album_artist
                        .clone()
                        .or_else(|| fields.is_compilation.then(|| "Various Artists".into()))
                        .or_else(|| file.read.first("ARTIST"))
                        .unwrap_or_default();
                    let key = format!("{}\u{1f}{}", fold(album), fold(&by));
                    match albums.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, files)) => files.push(file),
                        None => albums.push((key, vec![file])),
                    }
                }
                None => groups.extend(group_of(vec![self.lookup_song(file)], false)),
            }
        }
        for (_, files) in albums {
            groups.extend(group_of(
                files.into_iter().map(|f| self.lookup_song(f)).collect(),
                true,
            ));
        }
        groups
    }

    fn lookup_song(&self, file: &StagedFile) -> crate::lookup::store::Loaded {
        loaded(Seen {
            id: SongId(file.id),
            path: self.source(file).unwrap_or_default(),
            cloud_only: false,
            size: None,
            mtime: None,
            rel_path: file.name.clone(),
            fields: file.read.fields(),
            duration_ms: file.read.duration_ms.and_then(|d| i64::try_from(d).ok()),
            tags: file.read.by_field(),
        })
    }

    /// Keeps what lookup found for staged files, replacing what was found before.
    /// Returns how many suggestions there are now for them.
    pub fn record_lookup(&mut self, found: &[SongOutcome]) -> Result<usize, ImportError> {
        let mut count = 0;
        for outcome in found {
            let Ok(file) = self.file_mut(outcome.song.0) else {
                continue;
            };
            let current = file.read.by_field();
            file.suggestions = outcome
                .suggestions
                .iter()
                .map(|s| StagedSuggestion {
                    field: s.field,
                    current: current.get(s.field.as_str()).cloned().unwrap_or_default(),
                    suggested: s.values.clone(),
                    source: s.source,
                    release_title: s.release_title.clone(),
                    confidence: s.confidence,
                    media_type: s.media_type.clone(),
                })
                .collect();
            count += file.suggestions.len();
        }
        self.save()?;
        Ok(count)
    }

    /// Accepting suggestions for one staged file: the edit to save (the tag editor's
    /// changes) and the suggested cover's SHA-256 in the lookup cache, if it was accepted.
    /// The suggestions are dropped once accepted.
    pub fn accept(
        &mut self,
        id: Uuid,
        fields: &[Field],
    ) -> Result<(EditRequest, Option<String>), ImportError> {
        let file = self.file_mut(id)?;
        let mut request = EditRequest {
            songs: vec![SongId(id)],
            ..EditRequest::default()
        };
        let mut cover = None;
        for s in file
            .suggestions
            .iter()
            .filter(|s| fields.contains(&s.field))
        {
            match s.field {
                Field::Cover => cover = s.suggested.first().cloned(),
                field => request.changes.push(FieldChange::Set {
                    field: field.as_str().to_owned(),
                    values: s.suggested.clone(),
                    shown: None,
                }),
            }
        }
        file.suggestions.retain(|s| !fields.contains(&s.field));
        self.save()?;
        Ok((request, cover))
    }

    /// Drops suggestions for one staged file.
    pub fn dismiss(&mut self, id: Uuid, fields: &[Field]) -> Result<(), ImportError> {
        self.file_mut(id)?
            .suggestions
            .retain(|s| !fields.contains(&s.field));
        self.save()
    }
}

/// What the pattern is filled with for a staged file: its Tags as they are now (its
/// file name's stem stands in for a missing Title).
fn facts_of(file: &StagedFile) -> organize::FileFacts {
    let fields = file.read.fields();
    let number = |text: &str| {
        let digits: String = text
            .trim()
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse::<i64>().ok()
    };
    let several_discs = file
        .read
        .first("DISCNUMBER")
        .and_then(|d| d.split_once('/').and_then(|(_, total)| number(total)))
        .or_else(|| file.read.first("DISCTOTAL").and_then(|t| number(&t)))
        .or_else(|| file.read.first("TOTALDISCS").and_then(|t| number(&t)))
        .is_some_and(|n| n > 1);
    let stem = Path::new(&file.name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned());
    let values = organize::Values {
        title: fields.title.clone().or(stem),
        album: fields.album.clone(),
        album_artist: fields.album_artist.clone(),
        artist: file.read.first("ARTIST"),
        genre: file.read.first("GENRE"),
        year: fields.year,
        track: fields.track_no,
        disc: fields.disc_no,
        compilation: fields.is_compilation,
    };
    organize::FileFacts {
        album_key: organize::file_album_key(&values),
        values,
        several_discs,
        extension: extension(&file.name),
    }
}

/// Plans saving the tag editor's changes to staged files, as [`Staging::prepare_edit`]
/// got them ready: each job then writes its copy through the write guard
/// ([`SongJob::write`]), and [`Staging::record_edit`] records it.
pub fn plan_staged_edit(
    library: &Library,
    request: EditRequest,
    targets: &[StagedTarget],
) -> Result<SavePlan, ImportError> {
    Ok(tag_editor::plan_staged_edit(library, request, targets)?)
}

/// Copies a file's contents into a new file (which must not exist yet), with the
/// permissions a new file gets, so the copy can be written even if the original can't.
fn copy_contents(from: &Path, to: &Path) -> io::Result<()> {
    let mut source = std::fs::File::open(from)?;
    let mut dest = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)?;
    let copied = io::copy(&mut source, &mut dest).and_then(|_| dest.sync_all());
    if copied.is_err() {
        drop(dest);
        let _ = std::fs::remove_file(to);
    }
    copied
}

/// The Songs that have the audio `key` (hex), present ones first.
fn duplicates(library: &Library, key: Option<&str>) -> Result<Vec<SongRow>, ImportError> {
    let Some(key) = key.and_then(unhex) else {
        return Ok(Vec::new());
    };
    let ids: Vec<Vec<u8>> = library
        .conn()
        .prepare_cached(
            "SELECT id FROM song WHERE audio_key = ?1 AND audio_key_version = ?2
             ORDER BY status = 'present' DESC, rel_path",
        )?
        .query_map(rusqlite::params![key, AUDIO_KEY_VERSION], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut rows = Vec::with_capacity(ids.len());
    for id in ids {
        if let Ok(uuid) = Uuid::from_slice(&id)
            && let Some(row) = songs::song(library, SongId(uuid))?
        {
            rows.push(row);
        }
    }
    Ok(rows)
}

/// The Import page.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportView {
    pub files: Vec<StagedView>,
    /// Import is refused while the Library is open read-only.
    pub read_only: bool,
    pub root_folder: PathBuf,
    /// The pattern files are organized with.
    pub pattern: organize::PatternView,
    /// The page's conversion settings.
    pub conversion: Conversion,
    /// The formats this device converts to (`flac`, `aac`, `alac`).
    pub formats: Vec<String>,
    /// The AAC bit rates offered on this device, in kbps (none where AAC isn't).
    pub aac_bit_rates: Vec<u32>,
}

/// One staged file on the Import page.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedView {
    pub id: Uuid,
    pub name: String,
    pub original: Option<PathBuf>,
    /// Neither its copy nor its original can be found: it can't be imported.
    pub original_gone: bool,
    /// It has its own copy (it was edited).
    pub edited: bool,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
    /// The codec (`MP3`, `FLAC`, `AAC`…), else the extension.
    pub format: String,
    /// The Library's tag-gap checklist fields it leaves empty.
    pub gaps: Vec<String>,
    /// It has no Album: it would be a loose track.
    pub loose: bool,
    /// It can't be played; it isn't imported.
    pub problem: Option<Problem>,
    /// Its Tags were read leniently and can't be edited.
    pub read_only_tags: bool,
    /// Songs that already have its audio.
    pub duplicates: Vec<SongRow>,
    pub duplicate: Duplicate,
    /// The destination the user typed for it, if any.
    pub destination: Option<String>,
    /// Where it goes when organized (root-relative): `destination`, else the pattern's,
    /// with " (2)"… added if that name is taken, and the converted format's extension.
    pub planned: String,
    /// A number was added to `planned` because the name is taken.
    pub renamed: bool,
    /// How it was chosen to be stored ([`KEEP`] or a format); `None`: the default.
    pub convert_to: Option<String>,
    /// How it will be stored: [`KEEP`] or the format it will be converted to.
    pub store_as: String,
    /// The formats it can be converted to here (none unless it is lossless).
    pub convert_options: Vec<String>,
    /// Uncompressed audio (WAV, AIFF), for which FLAC is suggested.
    pub uncompressed: bool,
    pub suggestions: Vec<StagedSuggestion>,
}
