//! The tag editor (docs/spec/tag-editing.md): what the editor shows for one Song, a
//! selection or an Album, and saving the user's changes to the files behind the write
//! guard ([`crate::tags::write`]).
//!
//! **Showing** ([`editor_view`]): every editable field of the selected Songs, from the
//! tag cache. A field whose values differ across the selection has no `values` (the
//! editor shows `‹keep›`). Multi-value fields (those feeding a Facet, and any field a
//! file holds natively as several values) are shown as chips: the values split the way
//! Facets are (the Song's own Separators, else the Library's; Split Exceptions kept
//! whole; native values never split). DJ Data, technical fields, lyrics and ReplayGain
//! are never shown ([`crate::tags::write::is_editable_field`]).
//!
//! **Saving** is in three steps, so that no file is read or written while the Library is
//! held:
//!
//! 1. [`plan_edit`] (with the Library): checks the Library is open for changes, and
//!    turns the request into one [`SongJob`] per Song, carrying what writing it needs
//!    (path, cached values, Separators).
//! 2. [`SongJob::write`] (without it): re-reads the file, applies only the changed fields
//!    on top of what it holds now ([`patch`]), and writes them through the guard. A field
//!    set to a new value that changed on disk since the editor showed it is a
//!    [`Conflict`]: nothing is written to that file and both values are returned.
//! 3. [`record`] (with the Library): after a write, the tag cache, the `song` columns,
//!    Facets, Albums, the search index and Recordings are brought up to date at once
//!    ([`crate::scan::record_written`]), the Song's write failures are cleared and it is
//!    marked reviewed. A failed write goes to the Housekeeping Crate
//!    ([`crate::housekeeping::record_write_failure`]) with the edit it tried, for
//!    **Retry write** ([`plan_retry`]).
//!
//! Missing and unresolved Songs are never written. Cloud-only files are written only
//! when the request allows downloading them (the user confirmed); otherwise they are
//! skipped, and the write runs on a thread that forbids downloads, so a file that turned
//! cloud-only meanwhile is skipped too.

pub mod completions;
mod patch;
mod save;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::facets::{self, Facet, fold};
use crate::housekeeping::{self, CrateError, VariantField};
use crate::library::songs::absolute_path;
use crate::library::{Library, LibraryError};
use crate::queue::SongId;
use crate::tags::write::{CoverEdit, FieldEdit, TagEdit, is_editable_field};

pub use patch::JoinRule;
pub use save::{
    Conflict, Outcome, Recorded, SaveSummary, SongJob, SongReport, SongResult, UndoEdit, record,
};

/// The common fields, in the editor's order (docs/spec/tag-editing.md, "What can be
/// edited"). Each is shown even when no selected Song has it.
pub const COMMON_FIELDS: &[&str] = &[
    "TITLE",
    "ARTIST",
    "ALBUM",
    "ALBUMARTIST",
    "GENRE",
    "STYLE",
    "DATE",
    "TRACKNUMBER",
    "TRACKTOTAL",
    "DISCNUMBER",
    "DISCTOTAL",
    "COMPILATION",
    "COMPOSER",
    "COMMENT",
    "BPM",
    "INITIALKEY",
    "PUBLISHER",
    "ISRC",
    "GROUPING",
];

/// The fields *Edit album* edits: the ones the whole Album shares.
pub const ALBUM_FIELDS: &[&str] = &[
    "ALBUM",
    "ALBUMARTIST",
    "DATE",
    "GENRE",
    "STYLE",
    "COMPILATION",
    "DISCTOTAL",
];

/// Other names the reader reports a common field under, depending on the format: an
/// ID3v1 or RIFF year is `YEAR`, an ID3 `TBPM` frame is `TBPM`, a Vorbis key may be `KEY`
/// and a label `LABEL`. The editor shows them as the common field and writes back to
/// the name the file already uses.
const ALIASES: &[(&str, &[&str])] = &[
    ("DATE", &["DATE", "YEAR"]),
    ("BPM", &["BPM", "TBPM", "TMPO"]),
    ("INITIALKEY", &["INITIALKEY", "KEY"]),
    ("PUBLISHER", &["PUBLISHER", "LABEL"]),
];

/// The common field a reader's field name is shown as.
fn canonical(field: &str) -> &str {
    ALIASES
        .iter()
        .find(|(_, names)| names.contains(&field))
        .map_or(field, |(name, _)| name)
}

/// Why a Song isn't written, whatever the request says.
const MISSING: &str = "Missing: its file can no longer be found";
const UNRESOLVED: &str = "Unresolved: more than one file could be this Song";

/// What the editor shows for the selected Songs.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorView {
    pub songs: Vec<EditorSong>,
    /// The common fields first, then every other editable field any Song has, by name.
    pub fields: Vec<EditorField>,
    /// Songs that will be written whose files are cloud-only, and their total size:
    /// saving downloads and re-uploads them, so the editor asks first.
    pub cloud_only: usize,
    pub cloud_only_bytes: u64,
    /// For one Song: the Separators of each field that feeds a Facet, for **Separator
    /// for this Song…**. Empty for a selection.
    pub separators: Vec<FieldSeparators>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorSong {
    pub id: SongId,
    pub rel_path: String,
    pub title: Option<String>,
    pub cloud_only: bool,
    /// Why it won't be written (Missing, unresolved), if so.
    pub blocked: Option<String>,
}

/// One field as the editor shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorField {
    /// The normalised name (`TITLE`, `CATALOGNUMBER`…).
    pub field: String,
    pub common: bool,
    /// Shown as chips.
    pub multi: bool,
    /// The values, as chips for a multi-value field, when every Song has the same;
    /// `None` when they differ (`‹keep›`).
    pub values: Option<Vec<String>>,
    /// The values as the files hold them, when every Song has the same. Sent back as
    /// [`FieldChange::Set::shown`], so a change made on disk meanwhile is noticed.
    pub raw: Option<Vec<String>>,
    /// Every value any Song has (chips, first spelling of each), for **remove value from
    /// all**.
    pub all_values: Vec<String>,
    /// The Library has values to suggest while it is typed in
    /// ([`completions::completions`]).
    pub completes: bool,
}

/// A Facet field's Separators, the Library's and the Song's own.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldSeparators {
    pub field: String,
    pub library: Vec<String>,
    pub song: Option<Vec<String>>,
}

/// One change the user made. Field names are the editor's (common fields by their
/// common name); each Song's file is written under the name it already uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum FieldChange {
    /// The field's new values (chips for a multi-value field); none removes it.
    Set {
        field: String,
        values: Vec<String>,
        /// What the editor showed ([`EditorField::raw`]); `None` when it showed
        /// `‹keep›`, and each Song's tag cache is what it expected.
        #[serde(default)]
        shown: Option<Vec<String>>,
    },
    /// **Add value to all**: adds a chip where it isn't already (compared folded).
    Add { field: String, value: String },
    /// **Remove value from all** (compared folded).
    Remove { field: String, value: String },
    /// Renames a custom field, keeping its values.
    Rename { field: String, to: String },
    /// **Pick the spelling to keep**: every chip whose spelling-variant key is `key`
    /// becomes `to`.
    Respell {
        field: String,
        key: String,
        to: String,
    },
}

impl FieldChange {
    fn field(&self) -> &str {
        match self {
            Self::Set { field, .. }
            | Self::Add { field, .. }
            | Self::Remove { field, .. }
            | Self::Rename { field, .. }
            | Self::Respell { field, .. } => field,
        }
    }
}

/// Which value wins a [`Conflict`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Keep {
    /// The editor's: written over what the file holds now.
    Mine,
    /// The file's: the field is left as it is.
    Theirs,
}

/// The user's answer to a [`Conflict`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Resolution {
    pub song: SongId,
    pub field: String,
    pub keep: Keep,
}

/// A save: the same changes for every Song.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditRequest {
    pub songs: Vec<SongId>,
    #[serde(default)]
    pub changes: Vec<FieldChange>,
    /// Replace or remove the front cover. The app reads the picture's bytes.
    #[serde(skip)]
    pub cover: Option<CoverEdit>,
    /// The user agreed to download (and so re-upload) cloud-only files.
    #[serde(default)]
    pub allow_downloads: bool,
    #[serde(default)]
    pub resolutions: Vec<Resolution>,
}

#[derive(Debug, thiserror::Error)]
pub enum EditorError {
    #[error(transparent)]
    Library(#[from] LibraryError),
    #[error(transparent)]
    Crate(#[from] CrateError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error("Song {0} is not in this Library")]
    UnknownSong(Uuid),
    #[error("the field {0} can't be edited")]
    NotEditable(String),
    #[error("{0:?} isn't a spelling of that value")]
    NotASpelling(String),
    #[error("that failed write is no longer in the Housekeeping Crate")]
    NoFailure,
    #[error("this write failed before failed edits were kept; edit the Tags again instead")]
    CantRetry,
    #[error("the last edit was made in another Library")]
    OtherLibrary,
}

// ---------------------------------------------------------------------------------------
// Reading what the editor shows

/// One Song as the tag cache has it.
/// A file the editor works on that isn't a Song yet: a file staged for Import
/// ([`crate::import`]), in the staging folder `dir`. `values` are the Tags last read
/// from it.
#[derive(Debug, Clone)]
pub struct StagedTarget {
    pub(crate) id: SongId,
    pub(crate) dir: std::path::PathBuf,
    pub(crate) file_name: String,
    pub(crate) title: Option<String>,
    pub(crate) size: Option<i64>,
    pub(crate) values: BTreeMap<String, Vec<String>>,
}

struct CachedSong {
    id: SongId,
    rel_path: String,
    title: Option<String>,
    status: String,
    cloud_only: bool,
    size: Option<i64>,
    /// Values by reader field name, in order.
    values: BTreeMap<String, Vec<String>>,
}

impl CachedSong {
    fn load(conn: &Connection, id: SongId) -> rusqlite::Result<Option<Self>> {
        let row = conn
            .query_row(
                "SELECT rel_path, title, status, is_cloud_only, size FROM song WHERE id = ?1",
                [id.0.as_bytes()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, bool>(3)?,
                        r.get::<_, Option<i64>>(4)?,
                    ))
                },
            )
            .optional()?;
        let Some((rel_path, title, status, cloud_only, size)) = row else {
            return Ok(None);
        };
        let mut values: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut stmt = conn.prepare_cached(
            "SELECT field, value FROM tag WHERE song_id = ?1 ORDER BY field, ord",
        )?;
        for row in stmt.query_map([id.0.as_bytes()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })? {
            let (field, value) = row?;
            values.entry(field).or_default().push(value);
        }
        Ok(Some(Self {
            id,
            rel_path,
            title,
            status,
            cloud_only,
            size,
            values,
        }))
    }

    fn staged(target: &StagedTarget) -> Self {
        Self {
            id: target.id,
            rel_path: target.file_name.clone(),
            title: target.title.clone(),
            status: "present".into(),
            cloud_only: false,
            size: target.size,
            values: target.values.clone(),
        }
    }

    fn blocked(&self) -> Option<String> {
        match self.status.as_str() {
            "missing" => Some(MISSING.into()),
            "unresolved" => Some(UNRESOLVED.into()),
            _ => None,
        }
    }

    /// The reader's name this Song's file holds `field` (an editor name) under, if any.
    fn existing_name<'a>(&'a self, field: &'a str) -> Option<&'a str> {
        match ALIASES.iter().find(|(name, _)| *name == field) {
            Some((_, names)) => names.iter().copied().find(|n| self.values.contains_key(*n)),
            None => self.values.contains_key(field).then_some(field),
        }
    }

    /// The name to write `field` under: the one the file uses, else the editor's (an
    /// ID3 BPM goes into `TBPM`, which ID3 readers know, rather than `TXXX:BPM`).
    fn write_name(&self, field: &str) -> String {
        if let Some(name) = self.existing_name(field) {
            return name.to_owned();
        }
        let ext = self
            .rel_path
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .unwrap_or_default();
        if field == "BPM" && matches!(ext.as_str(), "mp3" | "aac" | "wav" | "aif" | "aiff") {
            "TBPM".into()
        } else {
            field.to_owned()
        }
    }

    /// A single-value field's values as the editor shows them. An ID3 `TRCK`/`TPOS`
    /// holds "3/12", read as the number; the total is shown as its own field.
    fn display(&self, field: &str) -> Vec<String> {
        let number = |pair: &str, part: usize| -> Vec<String> {
            patch::clean(&self.raw(pair))
                .iter()
                .filter_map(|v| v.split('/').nth(part).map(|p| p.trim().to_owned()))
                .filter(|p| !p.is_empty())
                .take(1)
                .collect()
        };
        match field {
            "TRACKNUMBER" | "DISCNUMBER" => number(field, 0),
            "TRACKTOTAL" | "DISCTOTAL" if self.raw(field).is_empty() => {
                number(&field.replace("TOTAL", "NUMBER"), 1)
            }
            _ => patch::clean(&self.raw(field)),
        }
    }

    fn raw(&self, field: &str) -> Vec<String> {
        self.existing_name(field)
            .and_then(|n| self.values.get(n))
            .cloned()
            .unwrap_or_default()
    }
}

/// The Library's Separator decisions, for chips and joining.
struct Rules {
    /// Field → the Library's Separators, for each field that feeds a Facet.
    facet_fields: HashMap<String, Vec<String>>,
    exceptions: Vec<String>,
}

impl Rules {
    fn load(library: &Library) -> Result<Self, LibraryError> {
        let mut facet_fields = HashMap::new();
        for facet in Facet::ALL {
            let field = facets::facet_field(library, facet)?;
            let separators = facets::separators(library, &field)?;
            facet_fields.insert(field, separators);
        }
        let exceptions = facets::split_exceptions(library)?
            .into_iter()
            .map(|e| e.value)
            .collect();
        Ok(Self {
            facet_fields,
            exceptions,
        })
    }

    /// How `field` (a reader's name) is split and joined for `song`; `None` for a field
    /// that feeds no Facet (its values are only ever native).
    fn join_rule(
        &self,
        library: &Library,
        song: SongId,
        field: &str,
    ) -> Result<Option<JoinRule>, LibraryError> {
        let Some(library_separators) = self.facet_fields.get(field) else {
            return Ok(None);
        };
        let own = facets::song_separators(library, song, field)?;
        Ok(Some(JoinRule {
            separators: own.unwrap_or_else(|| library_separators.clone()),
            library_first: library_separators
                .first()
                .cloned()
                .unwrap_or_else(|| facets::FALLBACK_SEPARATOR.into()),
            exceptions: self.exceptions.clone(),
        }))
    }
}

/// What the editor shows for `songs` (in the order given; unknown ones are left out).
pub fn editor_view(library: &Library, songs: &[SongId]) -> Result<EditorView, EditorError> {
    let conn = library.conn();
    let mut cached = Vec::with_capacity(songs.len());
    for &id in songs {
        if let Some(song) = CachedSong::load(conn, id)? {
            cached.push(song);
        }
    }
    view_of(library, &cached)
}

/// What the editor shows for files staged for Import ([`crate::import`]): the same view
/// as for Songs, from the Tags last read from each staged file.
pub(crate) fn staged_editor_view(
    library: &Library,
    targets: &[StagedTarget],
) -> Result<EditorView, EditorError> {
    let cached: Vec<CachedSong> = targets.iter().map(CachedSong::staged).collect();
    view_of(library, &cached)
}

fn view_of(library: &Library, cached: &[CachedSong]) -> Result<EditorView, EditorError> {
    let rules = Rules::load(library)?;

    let mut names: Vec<String> = COMMON_FIELDS.iter().map(|f| (*f).to_owned()).collect();
    let mut extended: Vec<String> = cached
        .iter()
        .flat_map(|s| s.values.keys())
        .map(|f| canonical(f).to_owned())
        .filter(|f| is_editable_field(f) && !COMMON_FIELDS.contains(&f.as_str()))
        .collect();
    extended.sort();
    extended.dedup();
    names.extend(extended);

    let mut fields = Vec::with_capacity(names.len());
    for name in names {
        let raws: Vec<Vec<String>> = cached.iter().map(|s| s.raw(&name)).collect();
        let mut song_rules = Vec::with_capacity(cached.len());
        for song in cached {
            song_rules.push(rules.join_rule(library, song.id, &song.write_name(&name))?);
        }
        let multi = rules.facet_fields.contains_key(&name) || raws.iter().any(|r| r.len() > 1);
        let chips: Vec<Vec<String>> = cached
            .iter()
            .zip(&raws)
            .zip(&song_rules)
            .map(|((song, raw), rule)| {
                if multi {
                    patch::chips(raw, rule.as_ref())
                } else {
                    song.display(&name)
                }
            })
            .collect();
        let same = |all: &[Vec<String>]| {
            all.first()
                .filter(|first| all.iter().all(|v| v == *first))
                .cloned()
                .or_else(|| all.is_empty().then(Vec::new))
        };
        let mut all_values: Vec<String> = Vec::new();
        for value in chips.iter().flatten() {
            if !all_values.iter().any(|v| fold(v) == fold(value)) {
                all_values.push(value.clone());
            }
        }
        fields.push(EditorField {
            common: COMMON_FIELDS.contains(&name.as_str()),
            multi,
            values: same(&chips),
            raw: same(&raws),
            all_values,
            completes: rules.facet_fields.contains_key(&name)
                || completions::completes_besides_facets(&name),
            field: name,
        });
    }

    let mut separators = Vec::new();
    if let [song] = cached {
        let mut facet_fields: Vec<_> = rules.facet_fields.iter().collect();
        facet_fields.sort_by_key(|(field, _)| {
            COMMON_FIELDS
                .iter()
                .position(|f| f == field)
                .unwrap_or(usize::MAX)
        });
        for (field, library_separators) in facet_fields {
            separators.push(FieldSeparators {
                field: field.clone(),
                library: library_separators.clone(),
                song: facets::song_separators(library, song.id, field)?,
            });
        }
    }

    let writable = || cached.iter().filter(|s| s.blocked().is_none());
    Ok(EditorView {
        cloud_only: writable().filter(|s| s.cloud_only).count(),
        cloud_only_bytes: writable()
            .filter(|s| s.cloud_only)
            .map(|s| s.size.map_or(0, |b| u64::try_from(b).unwrap_or(0)))
            .sum(),
        songs: cached
            .iter()
            .map(|s| EditorSong {
                id: s.id,
                rel_path: s.rel_path.clone(),
                title: s.title.clone(),
                cloud_only: s.cloud_only,
                blocked: s.blocked(),
            })
            .collect(),
        fields,
        separators,
    })
}

// ---------------------------------------------------------------------------------------
// Planning a save

/// The Songs of a save, ready to be written one by one.
#[derive(Debug, Clone)]
pub struct SavePlan {
    pub jobs: Vec<SongJob>,
    pub allow_downloads: bool,
}

/// Plans saving `request`: one job per Song. Fails, before anything is written, on a
/// read-only Library, an unknown Song or a field that can't be edited.
pub fn plan_edit(library: &Library, request: EditRequest) -> Result<SavePlan, EditorError> {
    library.require_read_write()?;
    check_fields(&request.changes)?;
    let rules = Rules::load(library)?;
    let cover = request.cover.map(Arc::new);
    let mut jobs = Vec::with_capacity(request.songs.len());
    for &song in &request.songs {
        let resolutions: HashMap<String, Keep> = request
            .resolutions
            .iter()
            .filter(|r| r.song == song)
            .map(|r| (r.field.clone(), r.keep))
            .collect();
        jobs.push(build_job(
            library,
            &rules,
            song,
            &request.changes,
            Vec::new(),
            cover.clone(),
            &resolutions,
        )?);
    }
    Ok(SavePlan {
        jobs,
        allow_downloads: request.allow_downloads,
    })
}

/// Plans saving the editor's changes to files staged for Import ([`crate::import`]):
/// the same jobs as for Songs, each writing its staged copy through the write guard.
/// The Library is only read (its Facet fields, Separators and Split Exceptions), so a
/// read-only Library can still prepare files; conflicts don't arise, the copy being the
/// app's own.
pub(crate) fn plan_staged_edit(
    library: &Library,
    request: EditRequest,
    targets: &[StagedTarget],
) -> Result<SavePlan, EditorError> {
    check_fields(&request.changes)?;
    let rules = Rules::load(library)?;
    let cover = request.cover.map(Arc::new);
    let mut jobs = Vec::with_capacity(request.songs.len());
    for &song in &request.songs {
        let target = targets
            .iter()
            .find(|t| t.id == song)
            .ok_or(EditorError::UnknownSong(song.0))?;
        jobs.push(build_job_for(
            library,
            &rules,
            CachedSong::staged(target),
            target.dir.clone(),
            &request.changes,
            Vec::new(),
            cover.clone(),
            &HashMap::new(),
        )?);
    }
    Ok(SavePlan {
        jobs,
        allow_downloads: false,
    })
}

fn check_fields(changes: &[FieldChange]) -> Result<(), EditorError> {
    for change in changes {
        let mut names = vec![change.field()];
        if let FieldChange::Rename { to, .. } = change {
            names.push(to);
        }
        for name in names {
            if !is_editable_field(name) {
                return Err(EditorError::NotEditable(name.to_owned()));
            }
        }
    }
    Ok(())
}

fn build_job(
    library: &Library,
    rules: &Rules,
    song: SongId,
    changes: &[FieldChange],
    exact: Vec<FieldEdit>,
    cover: Option<Arc<CoverEdit>>,
    resolutions: &HashMap<String, Keep>,
) -> Result<SongJob, EditorError> {
    let cached = CachedSong::load(library.conn(), song)?.ok_or(EditorError::UnknownSong(song.0))?;
    let root = library.root_folder().to_owned();
    build_job_for(
        library,
        rules,
        cached,
        root,
        changes,
        exact,
        cover,
        resolutions,
    )
}

/// The job writing `changes` to the file `cached` describes, `cached.rel_path` inside
/// `root`.
#[allow(clippy::too_many_arguments)]
fn build_job_for(
    library: &Library,
    rules: &Rules,
    cached: CachedSong,
    root: std::path::PathBuf,
    changes: &[FieldChange],
    exact: Vec<FieldEdit>,
    cover: Option<Arc<CoverEdit>>,
    resolutions: &HashMap<String, Keep>,
) -> Result<SongJob, EditorError> {
    let song = cached.id;
    let mut work = patch::Work {
        changes: Vec::with_capacity(changes.len()),
        cached: BTreeMap::new(),
        rules: HashMap::new(),
        resolutions: HashMap::new(),
        names: HashMap::new(),
        exact,
        cover,
        trust_disk: false,
    };
    // Field names as this Song's file has them.
    let name = |field: &str, work: &mut patch::Work| -> Result<String, EditorError> {
        let actual = cached.write_name(field);
        if !is_editable_field(&actual) {
            return Err(EditorError::NotEditable(actual));
        }
        if !work.cached.contains_key(&actual) {
            work.cached.insert(actual.clone(), cached.raw(field));
            if let Some(rule) = rules.join_rule(library, song, &actual)? {
                work.rules.insert(actual.clone(), rule);
            }
            work.names.insert(actual.clone(), field.to_owned());
            if let Some(&keep) = resolutions.get(field) {
                work.resolutions.insert(actual.clone(), keep);
            }
        }
        Ok(actual)
    };
    for change in changes {
        let change = match change.clone() {
            FieldChange::Set {
                field,
                values,
                shown,
            } => FieldChange::Set {
                field: name(&field, &mut work)?,
                values,
                shown,
            },
            FieldChange::Add { field, value } => FieldChange::Add {
                field: name(&field, &mut work)?,
                value,
            },
            FieldChange::Remove { field, value } => FieldChange::Remove {
                field: name(&field, &mut work)?,
                value,
            },
            FieldChange::Rename { field, to } => FieldChange::Rename {
                field: name(&field, &mut work)?,
                to: name(&to, &mut work)?,
            },
            FieldChange::Respell { field, key, to } => FieldChange::Respell {
                field: name(&field, &mut work)?,
                key,
                to,
            },
        };
        work.changes.push(change);
    }
    Ok(SongJob {
        song,
        path: absolute_path(&root, &cached.rel_path),
        root,
        blocked: cached.blocked(),
        cloud_only: cached.cloud_only,
        title: cached.title,
        rel_path: cached.rel_path,
        work,
        retry_of: None,
    })
}

/// The edit a failed write tried, as kept for **Retry write**.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StoredEdit {
    #[serde(default)]
    pub changes: Vec<FieldChange>,
    /// Values written as they are (an Undo): field and values.
    #[serde(default)]
    pub exact: Vec<(String, Vec<String>)>,
    /// `replace` (the bytes are in `write_failure.cover`) or `remove`.
    #[serde(default)]
    pub cover: Option<String>,
}

/// **Retry write** of a failed write (the Housekeeping Crate's write-failure item, by
/// its id): the same edit, planned again. The values the editor showed then are no
/// longer expected; what the file holds now is.
pub fn plan_retry(
    library: &Library,
    failure: i64,
    allow_downloads: bool,
) -> Result<SavePlan, EditorError> {
    library.require_read_write()?;
    let conn = library.conn();
    /// Song id, the stored edit, the new cover's bytes.
    type FailureRow = (Vec<u8>, Option<String>, Option<Vec<u8>>);
    let row: Option<FailureRow> = conn
        .query_row(
            "SELECT song_id, edit, cover FROM write_failure WHERE id = ?1",
            [failure],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let (song, edit, cover_bytes) = row.ok_or(EditorError::NoFailure)?;
    let song = SongId(Uuid::from_slice(&song).map_err(|_| EditorError::NoFailure)?);
    let stored: StoredEdit = edit
        .as_deref()
        .and_then(|e| serde_json::from_str(e).ok())
        .ok_or(EditorError::CantRetry)?;
    let changes: Vec<FieldChange> = stored
        .changes
        .into_iter()
        .map(|c| match c {
            FieldChange::Set { field, values, .. } => FieldChange::Set {
                field,
                values,
                shown: None,
            },
            other => other,
        })
        .collect();
    check_fields(&changes)?;
    let cover = match stored.cover.as_deref() {
        Some("replace") => Some(CoverEdit::Replace(
            cover_bytes.ok_or(EditorError::CantRetry)?,
        )),
        Some("remove") => Some(CoverEdit::Remove),
        _ => None,
    };
    let exact = stored
        .exact
        .into_iter()
        .map(|(field, values)| FieldEdit {
            field,
            values,
            expected: None,
        })
        .collect();
    let rules = Rules::load(library)?;
    let mut job = build_job(
        library,
        &rules,
        song,
        &changes,
        exact,
        cover.map(Arc::new),
        &HashMap::new(),
    )?;
    // Nobody is shown a conflict for a retry: what the file holds now is the base.
    job.work.trust_disk = true;
    job.retry_of = Some(failure);
    Ok(SavePlan {
        jobs: vec![job],
        allow_downloads,
    })
}

/// **Pick the spelling to keep** for a spelling-variant item (its subject from the
/// Housekeeping Crate): writes `spelling` to every Song that has a variant of it.
pub fn plan_spelling(
    library: &Library,
    subject: &str,
    spelling: &str,
    allow_downloads: bool,
) -> Result<SavePlan, EditorError> {
    library.require_read_write()?;
    let (variant, key) = housekeeping::parse_variant_subject(subject).ok_or(CrateError::NoItem)?;
    let (field, key) = match variant {
        VariantField::Album => (
            "ALBUM".to_owned(),
            key.split_once('\u{1f}').map_or(key, |(_, album)| album),
        ),
        VariantField::Artist => (facets::facet_field(library, Facet::Artist)?, key),
        VariantField::AlbumArtist => (facets::facet_field(library, Facet::AlbumArtist)?, key),
        VariantField::Genre => (facets::facet_field(library, Facet::Genre)?, key),
        VariantField::Style => (facets::facet_field(library, Facet::Style)?, key),
    };
    let spelling = spelling.trim();
    if spelling.is_empty() || housekeeping::variant_key(spelling) != key {
        return Err(EditorError::NotASpelling(spelling.to_owned()));
    }
    let songs = housekeeping::variant_songs(library, subject)?;
    plan_edit(
        library,
        EditRequest {
            songs,
            changes: vec![FieldChange::Respell {
                field,
                key: key.to_owned(),
                to: spelling.to_owned(),
            }],
            cover: None,
            allow_downloads,
            resolutions: Vec::new(),
        },
    )
}

/// **Undo** of the last edit: writes the previous values back through the guard, to
/// the Songs that were saved. A value changed on disk since is a conflict, left alone.
pub fn plan_undo(library: &Library, undo: &UndoEdit) -> Result<SavePlan, EditorError> {
    library.require_read_write()?;
    if undo.library != library.id() {
        return Err(EditorError::OtherLibrary);
    }
    let rules = Rules::load(library)?;
    let mut jobs = Vec::with_capacity(undo.songs.len());
    for (song, edit) in &undo.songs {
        let job = build_job(
            library,
            &rules,
            *song,
            &[],
            edit.fields.clone(),
            edit.cover.clone().map(Arc::new),
            &HashMap::new(),
        );
        match job {
            Ok(job) => jobs.push(job),
            // Removed from the Library since: nothing to undo.
            Err(EditorError::UnknownSong(_)) => {}
            Err(e) => return Err(e),
        }
    }
    // The files were downloaded for the edit; putting them back needs the same.
    Ok(SavePlan {
        jobs,
        allow_downloads: true,
    })
}

/// Stores the edit a failed write tried on its `write_failure` row, for Retry.
fn store_failed_edit(conn: &Connection, failure: i64, work: &patch::Work) -> rusqlite::Result<()> {
    let names = |field: &str| {
        work.names
            .get(field)
            .cloned()
            .unwrap_or_else(|| field.into())
    };
    let changes = work
        .changes
        .iter()
        .cloned()
        .map(|c| match c {
            FieldChange::Set {
                field,
                values,
                shown,
            } => FieldChange::Set {
                field: names(&field),
                values,
                shown,
            },
            FieldChange::Add { field, value } => FieldChange::Add {
                field: names(&field),
                value,
            },
            FieldChange::Remove { field, value } => FieldChange::Remove {
                field: names(&field),
                value,
            },
            FieldChange::Rename { field, to } => FieldChange::Rename {
                field: names(&field),
                to: names(&to),
            },
            FieldChange::Respell { field, key, to } => FieldChange::Respell {
                field: names(&field),
                key,
                to,
            },
        })
        .collect();
    let (cover, bytes) = match work.cover.as_deref() {
        Some(CoverEdit::Replace(bytes)) => (Some("replace".to_owned()), Some(bytes.as_slice())),
        Some(CoverEdit::Remove) => (Some("remove".to_owned()), None),
        None => (None, None),
    };
    let stored = StoredEdit {
        changes,
        exact: work
            .exact
            .iter()
            .map(|f| (f.field.clone(), f.values.clone()))
            .collect(),
        cover,
    };
    conn.execute(
        "UPDATE write_failure SET edit = ?2, cover = ?3 WHERE id = ?1",
        params![
            failure,
            serde_json::to_string(&stored).unwrap_or_default(),
            bytes
        ],
    )?;
    Ok(())
}

/// The front cover's bytes as an Undo would put them back: `None` when there is none.
fn front_cover(path: &std::path::Path) -> Option<Vec<u8>> {
    use lofty::file::FileType;
    use lofty::picture::PictureType;
    use lofty::prelude::*;
    let file = lofty::probe::Probe::open(path)
        .ok()?
        .options(lofty::config::ParseOptions::new().read_properties(false))
        .guess_file_type()
        .ok()?
        .read()
        .ok()?;
    let mp4 = file.file_type() == FileType::Mp4;
    let pictures = || file.tags().iter().flat_map(|t| t.pictures());
    let picture = if mp4 {
        // MP4 pictures carry no type; the first is the front cover.
        pictures().next()
    } else {
        pictures().find(|p| p.pic_type() == PictureType::CoverFront)
    }?;
    Some(picture.data().to_vec())
}

impl TagEdit {
    fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.cover.is_none()
    }
}
