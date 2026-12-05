//! Writing Tags behind the write guard (docs/spec/tag-editing.md, "Saving").
//!
//! [`write_tags`] applies a field-level patch to one file:
//!
//! 1. Re-reads the file's current Tags. A field whose `expected` values no longer match
//!    the file fails with [`WriteError::Conflict`] before anything is written.
//! 2. Copies the file to a temporary file in the same folder and writes the patch into
//!    the copy with lofty's format-specific types (`apply.rs`), keeping the ID3 version
//!    that was read (an MP3 with no ID3v2 tag gets ID3v2.3). ID3v2.4-only frames in an
//!    ID3v2.3 tag, which lofty would drop, are carried through (`keep_v24.rs`).
//! 3. Re-reads the copy and checks, against the original:
//!    - the DJ Data fingerprint ([`super::dj_fingerprint`]): same items, same order,
//!      byte-identical;
//!    - the audio key ([`crate::audio_key`]);
//!    - the ID3 version;
//!    - every field the patch didn't touch reads back the same, and every field it did
//!      touch reads back as written.
//! 4. Swaps the copy in with an atomic rename, unless the original changed meanwhile.
//!
//! If anything differs the copy is deleted and the original is left exactly as it was
//! ("rolled back"); the error says what differed.
//!
//! Field names are the normalised names [`super::read_file`] reports (`TITLE`,
//! `ALBUMARTIST`, `STYLE`, `CATALOGNUMBER`…). Each value is written as its own native
//! value (a `\0`-separated ID3 frame, repeated Vorbis Comments, several MP4 `data`
//! atoms). Joining values with a Separator, when the editor wants one string, is the
//! caller's choice.
//!
//! Cloud-only files: the copy reads the whole file, which downloads it (the spec asks the
//! user to confirm that first). On a thread that forbids downloads the write fails with
//! [`WriteError::CloudOnly`] and nothing is touched.

mod apply;
mod keep_v24;
mod replace;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use lofty::probe::Probe;

use super::dj_data::is_dj_text_key;
use super::fingerprint::{self, FingerprintError};
use super::{FileTags, ReadError, read_file};
use crate::audio_key::{AudioKey, AudioKeyError, audio_key};

/// A field-level patch for one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagEdit {
    pub fields: Vec<FieldEdit>,
    pub cover: Option<CoverEdit>,
}

/// New values for one field. No values (or only empty ones) removes the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldEdit {
    /// The normalised field name, upper case (`TITLE`, `STYLE`, `CATALOGNUMBER`).
    pub field: String,
    pub values: Vec<String>,
    /// The values the editor showed (from the tag cache). If the file now holds
    /// something else, the write fails with [`WriteError::Conflict`]. `None` skips the
    /// check (e.g. after the user chose which value wins).
    pub expected: Option<Vec<String>>,
}

impl FieldEdit {
    /// Sets `field` to `values`, whatever the file holds now.
    pub fn set(field: &str, values: &[&str]) -> Self {
        Self {
            field: field.to_owned(),
            values: values.iter().map(|v| (*v).to_owned()).collect(),
            expected: None,
        }
    }

    /// Removes `field`.
    pub fn remove(field: &str) -> Self {
        Self::set(field, &[])
    }

    fn new_values(&self) -> Vec<&str> {
        self.values
            .iter()
            .map(String::as_str)
            .filter(|v| !v.trim().is_empty())
            .collect()
    }
}

/// A change to the embedded front cover. Other pictures are kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoverEdit {
    /// The image file's bytes (JPEG, PNG, GIF, BMP or TIFF).
    Replace(Vec<u8>),
    Remove,
}

/// The largest front cover written, in bytes.
pub const MAX_COVER_BYTES: usize = 16 * 1024 * 1024;

/// Checks a new front cover before anything is written: a JPEG, PNG, GIF, BMP or TIFF
/// image of at most [`MAX_COVER_BYTES`]. [`write_tags`] checks it too; the editor
/// checks first so a bad picture fails the save once, not once per file.
pub fn check_cover(bytes: &[u8]) -> Result<(), WriteError> {
    if bytes.len() > MAX_COVER_BYTES {
        return Err(WriteError::InvalidEdit(format!(
            "the cover is too large ({:.1} MB; at most {} MB)",
            bytes.len() as f64 / (1024.0 * 1024.0),
            MAX_COVER_BYTES / (1024 * 1024)
        )));
    }
    apply::picture(bytes).map(|_| ())
}

/// A successful write.
#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    /// The file's Tags just before the write (for Undo and for refreshing the cache).
    pub before: FileTags,
    /// The file's Tags now.
    pub after: FileTags,
    /// The audio key, unchanged by the write.
    pub audio_key: AudioKey,
}

/// Why a write didn't happen. In every case the file is as it was.
#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    /// The file is cloud-only and this thread may not download it.
    #[error("the file is cloud-only")]
    CloudOnly,
    #[error(transparent)]
    Io(io::Error),
    /// The file's Tags or DJ Data can't be read, so it can't be written safely.
    #[error("can't read the file: {0}")]
    Unreadable(String),
    /// Writing this format isn't supported.
    #[error("can't write Tags to this kind of file: {0}")]
    Unsupported(String),
    /// The file's Tags could only be read leniently (see [`FileTags::read_leniently`]):
    /// writing them back could lose the parts that couldn't be read. Holds why lofty
    /// refused the file.
    #[error(
        "this file's Tags are partly damaged, so OpenTransorma only reads them and won't \
         write to the file. Repair its Tags with another tag editor (or re-rip or \
         re-download it), then try again. (Details: {0})"
    )]
    ReadOnly(String),
    /// The patch touches DJ Data, a technical field or lyrics, which are never edited.
    #[error("the field {0} can't be edited")]
    ProtectedField(String),
    /// The patch itself is invalid (a bad field name, value or picture).
    #[error("{0}")]
    InvalidEdit(String),
    /// A field changed on disk since the editor read it.
    #[error("{field} changed on disk since it was read")]
    Conflict {
        field: String,
        on_disk: Vec<String>,
        expected: Vec<String>,
    },
    /// lofty failed to write the copy.
    #[error("writing the Tags failed: {0}")]
    WriteFailed(String),
    /// The written copy differs from the original in a way the edit doesn't explain
    /// (DJ Data, audio, ID3 version or an untouched field), so it was thrown away.
    #[error("the write was rolled back: {0}")]
    Verification(String),
    /// The file changed on disk while it was being saved; nothing was replaced.
    #[error("the file changed on disk while it was being saved")]
    ChangedDuringSave,
}

impl WriteError {
    fn from_io(e: io::Error) -> Self {
        if crate::scan::is_download_refused(&e) {
            Self::CloudOnly
        } else {
            Self::Io(e)
        }
    }
}

impl From<ReadError> for WriteError {
    fn from(e: ReadError) -> Self {
        match e {
            ReadError::CloudOnly => Self::CloudOnly,
            ReadError::Io(e) => Self::from_io(e),
            ReadError::Unimportable(why) => Self::Unreadable(why.detail),
        }
    }
}

impl From<FingerprintError> for WriteError {
    fn from(e: FingerprintError) -> Self {
        match e {
            FingerprintError::Io(e) => Self::from_io(e),
            FingerprintError::Unreadable(why) => Self::Unreadable(why),
        }
    }
}

impl From<AudioKeyError> for WriteError {
    fn from(e: AudioKeyError) -> Self {
        match e {
            AudioKeyError::Io(e) => Self::from_io(e),
            AudioKeyError::Unrecognised(why) => Self::Unreadable(why),
        }
    }
}

/// Writes `edit` into the Tags of the local file at `path`, behind the write guard
/// (see the module docs).
///
/// An edit with no field changes and no cover change writes nothing.
pub fn write_tags(path: &Path, edit: &TagEdit) -> Result<Written, WriteError> {
    write_tags_with(path, edit, |_| Ok(()))
}

/// [`write_tags`], running `tamper` on the written copy before it is verified (tests
/// use it to force a verification failure).
pub(crate) fn write_tags_with(
    path: &Path,
    edit: &TagEdit,
    tamper: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<Written, WriteError> {
    validate(edit)?;
    let path = resolve(path)?;
    let stamp = stamp(&path)?;

    let before = read_file(&path)?;
    if let Some(why) = &before.read_leniently {
        return Err(WriteError::ReadOnly(why.clone()));
    }
    for f in &edit.fields {
        if let Some(expected) = &f.expected {
            let on_disk: Vec<String> = before.get(&f.field).map(str::to_owned).collect();
            if &on_disk != expected {
                return Err(WriteError::Conflict {
                    field: f.field.clone(),
                    on_disk,
                    expected: expected.clone(),
                });
            }
        }
    }
    let key = audio_key(&path)?;
    if edit.fields.is_empty() && edit.cover.is_none() {
        return Ok(Written {
            after: before.clone(),
            before,
            audio_key: key,
        });
    }
    let original = fingerprint::scan(&path)?;
    let file_type = {
        let reader = BufReader::new(File::open(&path).map_err(WriteError::from_io)?);
        Probe::new(reader)
            .options(super::parse_options())
            .guess_file_type()
            .map_err(WriteError::from_io)?
            .file_type()
            .ok_or_else(|| WriteError::Unsupported("not a recognised audio file".into()))?
    };

    let copy = replace::TempCopy::of(&path).map_err(WriteError::from_io)?;
    {
        let mut file = File::options()
            .read(true)
            .write(true)
            .open(copy.path())
            .map_err(WriteError::from_io)?;
        apply::apply(&mut file, file_type, edit, original.id3_chunk_id)?;
        // A write handle: Windows needs one for `sync_all`.
        file.sync_all().map_err(WriteError::from_io)?;
    }
    tamper(copy.path()).map_err(WriteError::from_io)?;

    let after = verify(copy.path(), edit, &before, &original.fingerprint, key)?;
    if self::stamp(&path)? != stamp {
        return Err(WriteError::ChangedDuringSave);
    }
    copy.replace(&path).map_err(WriteError::from_io)?;
    Ok(Written {
        before,
        after,
        audio_key: key,
    })
}

/// Checks the written copy against the original; returns the copy's Tags.
fn verify(
    copy: &Path,
    edit: &TagEdit,
    before: &FileTags,
    original: &fingerprint::DjFingerprint,
    key: AudioKey,
) -> Result<FileTags, WriteError> {
    let fail = |why: String| WriteError::Verification(why);
    let written = fingerprint::scan(copy).map_err(|e| fail(format!("{e}")))?;
    if &written.fingerprint != original {
        return Err(fail(original.describe_difference(&written.fingerprint)));
    }
    match audio_key(copy) {
        Ok(k) if k == key => {}
        Ok(_) => return Err(fail("the audio changed".into())),
        Err(e) => return Err(fail(format!("the audio can't be found any more: {e}"))),
    }
    let after = read_file(copy).map_err(|e| fail(format!("the file can't be read back: {e}")))?;
    let (was, now) = (
        before.properties.id3_version.as_deref(),
        after.properties.id3_version.as_deref(),
    );
    if matches!(was, Some("ID3v2.3" | "ID3v2.4")) && was != now {
        return Err(fail(format!(
            "the ID3 version changed from {} to {}",
            was.unwrap_or("none"),
            now.unwrap_or("none")
        )));
    }

    let touched = touched_fields(edit);
    let (old, new) = (by_field(before), by_field(&after));
    for field in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
        if !touched.contains(field.as_str()) && old.get(field) != new.get(field) {
            return Err(fail(format!(
                "{field} changed from {:?} to {:?} although it wasn't edited",
                old.get(field).cloned().unwrap_or_default(),
                new.get(field).cloned().unwrap_or_default()
            )));
        }
    }
    for f in &edit.fields {
        if is_number_pair(&f.field) {
            continue;
        }
        let wanted = f.new_values();
        let got: Vec<&str> = after.get(&f.field).collect();
        if got != wanted {
            return Err(fail(format!(
                "{} reads back as {got:?}, not {wanted:?}",
                f.field
            )));
        }
    }
    Ok(after)
}

/// The fields whose read-back values an edit may change. Track and disc numbers and
/// totals share one ID3 frame, so editing one may change how the other reads; `DATE`
/// and `YEAR` are compared as one (see [`by_field`]).
fn touched_fields(edit: &TagEdit) -> BTreeSet<&str> {
    let mut touched = BTreeSet::new();
    for f in &edit.fields {
        touched.insert(f.field.as_str());
        match f.field.as_str() {
            "TRACKNUMBER" | "TRACKTOTAL" => touched.extend(["TRACKNUMBER", "TRACKTOTAL"]),
            "DISCNUMBER" | "DISCTOTAL" => touched.extend(["DISCNUMBER", "DISCTOTAL"]),
            "DATE" | "YEAR" => touched.extend(["DATE", "YEAR"]),
            _ => {}
        }
    }
    touched
}

fn is_number_pair(field: &str) -> bool {
    matches!(
        field,
        "TRACKNUMBER" | "TRACKTOTAL" | "DISCNUMBER" | "DISCTOTAL"
    )
}

/// Values by field. `YEAR` counts as `DATE`: the reader names an ID3v1 or RIFF year
/// `YEAR` and an ID3v2 one `DATE`, and a new ID3v2 tag takes over an ID3v1 tag's year.
fn by_field(tags: &FileTags) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for v in &tags.values {
        let field = if v.field == "YEAR" { "DATE" } else { &v.field };
        map.entry(field.to_owned())
            .or_default()
            .push(v.value.clone());
    }
    map
}

/// Fields that are never edited (docs/spec/tag-editing.md, "Never shown and never
/// editable"), besides DJ Data: technical fields, lyrics, pictures stored as text, and
/// ReplayGain (written by no one in v1).
const PROTECTED_FIELDS: &[&str] = &[
    "ITUNSMPB",
    "ITUNNORM",
    "ITUNPGAP",
    "ENCODER",
    "ENCODEDBY",
    "ENCODERSETTINGS",
    "ENCODING",
    "LYRICS",
    "UNSYNCEDLYRICS",
    "METADATA_BLOCK_PICTURE",
    "COVERART",
    "COVERARTMIME",
    "WXXX",
];

/// Whether `name` is a valid field name: upper-case ASCII, no `=`.
fn is_valid_field_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| (0x20..=0x7d).contains(&b) && b != b'=' && !b.is_ascii_lowercase())
}

/// DJ Data, technical fields, lyrics and ReplayGain: never shown in the editor, never
/// written.
fn is_protected_field(name: &str) -> bool {
    is_dj_text_key(name) || PROTECTED_FIELDS.contains(&name) || name.starts_with("REPLAYGAIN_")
}

/// Whether the tag editor may show and write the field `name` (a normalised name as
/// [`super::read_file`] reports it): a valid name that isn't DJ Data, a technical field,
/// lyrics or ReplayGain. [`write_tags`] refuses every other field.
pub fn is_editable_field(name: &str) -> bool {
    is_valid_field_name(name) && !is_protected_field(name)
}

fn validate(edit: &TagEdit) -> Result<(), WriteError> {
    if let Some(CoverEdit::Replace(bytes)) = &edit.cover {
        check_cover(bytes)?;
    }
    let mut seen = BTreeSet::new();
    for f in &edit.fields {
        let name = f.field.as_str();
        if !is_valid_field_name(name) {
            return Err(WriteError::InvalidEdit(format!(
                "{name:?} isn't a valid field name (upper-case ASCII, no '=')"
            )));
        }
        if is_protected_field(name) {
            return Err(WriteError::ProtectedField(name.to_owned()));
        }
        if !seen.insert(name) {
            return Err(WriteError::InvalidEdit(format!(
                "{name} is edited twice in one save"
            )));
        }
        if f.values.iter().any(|v| v.contains('\0')) {
            return Err(WriteError::InvalidEdit(format!(
                "a value of {name} contains a NUL character"
            )));
        }
    }
    Ok(())
}

/// Writes go to the file a symbolic link points at, so the link itself stays a link.
fn resolve(path: &Path) -> Result<PathBuf, WriteError> {
    let meta = std::fs::symlink_metadata(path).map_err(WriteError::from_io)?;
    if meta.file_type().is_symlink() {
        std::fs::canonicalize(path).map_err(WriteError::from_io)
    } else if meta.is_file() {
        Ok(path.to_owned())
    } else {
        Err(WriteError::Unsupported("not a regular file".into()))
    }
}

/// Size and modification time: how the write notices the file changing under it.
fn stamp(path: &Path) -> Result<(u64, Option<SystemTime>), WriteError> {
    let meta = std::fs::metadata(path).map_err(WriteError::from_io)?;
    Ok((meta.len(), meta.modified().ok()))
}
