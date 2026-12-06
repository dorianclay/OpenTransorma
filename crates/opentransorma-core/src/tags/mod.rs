//! Reading a file's Tags and audio properties (docs/spec/scanning.md, "First scan").
//!
//! [`read_file`] reads one local file with lofty and returns every *text* Tag under a
//! normalised field name (Vorbis Comment style: `ARTIST`, `ALBUMARTIST`, `GROUPING`,
//! `STYLE`…), plus the audio properties the `song` table keeps. It never returns
//! binary data: pictures, GEOB, PRIV and other binary frames and atoms are dropped, and
//! so is DJ Data such as Serato's `----:com.serato.dj:*` MP4 atoms and `SERATO_*`
//! comments.
//!
//! Values are returned as the file holds them. A field that holds several values
//! natively (an ID3v2.4 multi-value frame, repeated Vorbis Comments) yields several
//! [`TagValue`]s; a single value such as `Charli xcx, Billie Eilish` is left whole.
//! Splitting on Separators and deriving Facets happen on top of the `tag` table, in
//! [`crate::facets`].
//!
//! Writing Tags goes through the write guard in [`write`], which checks the DJ Data
//! [`fingerprint`](dj_fingerprint) and the audio key around every write.

mod dj_data;
mod fingerprint;
mod lenient;
mod native;
mod unimportable;
pub mod write;

pub use fingerprint::{DjFingerprint, DjItem, FingerprintError, dj_fingerprint};
pub use unimportable::{Unimportable, UnimportableCause};

/// An MP3 lofty refuses but the player plays, for other modules' tests.
#[cfg(test)]
pub(crate) use lenient::tests::mp3_lofty_refuses as lenient_fixture;

use std::fs::File;
use std::io::{self, BufReader, Seek};
use std::path::Path;

use lofty::config::ParseOptions;
use lofty::file::FileType;
use lofty::probe::Probe;

/// How far lofty looks past an ID3v2 tag (or from the start of the file) for the first
/// MPEG frame. lofty's default, 1 KiB, misses MP3s with more padding or junk than that
/// after their tag, which the player plays; this window is used for reading and for
/// writing alike, so such files are read and written normally.
pub(crate) const MAX_JUNK_BYTES: usize = 64 * 1024;

/// The options every Tag read uses.
pub(crate) fn parse_options() -> ParseOptions {
    ParseOptions::new()
        .read_cover_art(false)
        .max_junk_bytes(MAX_JUNK_BYTES)
}

/// One text Tag value under its normalised field name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagValue {
    /// Upper-case, Vorbis Comment style (`TITLE`, `ALBUMARTIST`, `STYLE`…).
    pub field: String,
    pub value: String,
}

/// What [`read_file`] found in one file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileTags {
    /// Every text Tag in file order. A field that appears more than once holds several
    /// values natively.
    pub values: Vec<TagValue>,
    pub properties: AudioProperties,
    /// Set when lofty couldn't parse the file and its Tags were read leniently instead
    /// (see [`lenient`]): lofty's message. The write guard refuses such files.
    pub read_leniently: Option<String>,
}

/// Audio properties, as kept on `song`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioProperties {
    /// `MP3`, `AAC`, `ALAC`, `FLAC`, `Vorbis`, `Opus`, `PCM`…
    pub codec: Option<String>,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
    pub channels: Option<u8>,
    pub duration_ms: Option<u64>,
    /// `ID3v2.2`, `ID3v2.3`, `ID3v2.4` or `ID3v1`, when the Tags come from an ID3 tag.
    pub id3_version: Option<String>,
}

/// The single-valued Facet fields copied onto `song`. Splitting multi-value fields
/// (Artists, Genres, Styles) is not done here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SongFields {
    pub title: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub year: Option<i64>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub is_compilation: bool,
    pub isrc: Option<String>,
}

/// Why a file's Tags weren't read.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    /// The file is cloud-only and this thread may not download it. Try again when it is
    /// local.
    #[error("the file is cloud-only")]
    CloudOnly,
    /// Not audio the app can import (unknown format, DRM, corrupt).
    #[error("can't import: {0}")]
    Unimportable(Unimportable),
    /// Couldn't read the file (gone, no permission…). Nothing is known about it.
    #[error(transparent)]
    Io(io::Error),
}

impl ReadError {
    /// Classifies an I/O error: a refused download means cloud-only.
    pub fn from_io(e: io::Error) -> Self {
        if crate::scan::is_download_refused(&e) {
            Self::CloudOnly
        } else {
            Self::Io(e)
        }
    }
}

impl FileTags {
    /// The values of `field`, in order.
    pub fn get<'a>(&'a self, field: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.values
            .iter()
            .filter(move |v| v.field == field)
            .map(|v| v.value.as_str())
    }

    fn first(&self, field: &str) -> Option<String> {
        self.get(field)
            .map(str::trim)
            .find(|v| !v.is_empty())
            .map(str::to_owned)
    }

    /// The Facet fields `song` keeps a copy of. Multi-valued fields keep their first
    /// value here; the `tag` table has them all.
    pub fn song_fields(&self) -> SongFields {
        SongFields {
            title: self.first("TITLE"),
            album: self.first("ALBUM"),
            album_artist: self.first("ALBUMARTIST"),
            year: self
                .first("DATE")
                .or_else(|| self.first("YEAR"))
                .and_then(|d| parse_year(&d)),
            track_no: self.first("TRACKNUMBER").and_then(|n| parse_number(&n)),
            disc_no: self.first("DISCNUMBER").and_then(|n| parse_number(&n)),
            is_compilation: self
                .first("COMPILATION")
                .is_some_and(|c| matches!(c.to_ascii_lowercase().as_str(), "1" | "true" | "yes")),
            isrc: self.first("ISRC"),
        }
    }
}

/// `2019`, `2019-05-03`, `2019-05-03T12:00` → 2019.
fn parse_year(date: &str) -> Option<i64> {
    let digits: String = date.chars().take_while(char::is_ascii_digit).collect();
    if digits.len() == 4 {
        digits.parse().ok()
    } else {
        None
    }
}

/// `3`, `03`, `3/12` → 3.
fn parse_number(n: &str) -> Option<i64> {
    let digits: String = n.trim().chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok().filter(|n| *n > 0)
}

/// Reads the Tags and audio properties of the local file at `path`.
///
/// This only reads; it doesn't check that the audio can be decoded. On a thread that
/// forbids downloads, a cloud-only file fails with [`ReadError::CloudOnly`].
///
/// An MPEG file lofty refuses but the player decodes (a malformed ID3v2 frame, for
/// instance) is read leniently instead: see [`lenient`]. Its [`FileTags::read_leniently`]
/// says so, and the write guard won't write to it.
pub fn read_file(path: &Path) -> Result<FileTags, ReadError> {
    match read_with_lofty(path) {
        Err(ReadError::Unimportable(why)) => lenient::read(path, why),
        other => other,
    }
}

fn read_with_lofty(path: &Path) -> Result<FileTags, ReadError> {
    let file = File::open(path).map_err(ReadError::from_io)?;
    if file.metadata().map_err(ReadError::from_io)?.len() == 0 {
        return Err(ReadError::Unimportable(Unimportable::new(
            UnimportableCause::Empty,
            "the file is empty (0 bytes)",
        )));
    }
    let mut reader = BufReader::new(file);
    let options = parse_options();
    let probe = Probe::new(&mut reader)
        .options(options)
        .guess_file_type()
        .map_err(ReadError::from_io)?;
    let Some(file_type) = probe.file_type() else {
        return Err(ReadError::Unimportable(Unimportable::new(
            UnimportableCause::NotAudio,
            "not a recognised audio file",
        )));
    };
    reader.rewind().map_err(ReadError::from_io)?;
    native::read(&mut reader, file_type, options).map_err(|e| classify(&*e))
}

/// An I/O error anywhere in lofty's error chain is about the file, not its format
/// (except running out of data, invalid data or an invalid seek, which mean the file is
/// damaged). Anything else lofty refuses is a damaged file, unless the reader refused
/// it for a reason of its own ([`native::Refused`]: DRM, an unsupported codec).
fn classify(e: &(dyn std::error::Error + 'static)) -> ReadError {
    let mut source = Some(e);
    while let Some(err) = source {
        if let Some(refused) = err.downcast_ref::<native::Refused>() {
            return ReadError::Unimportable(Unimportable::new(refused.0, refused.1));
        }
        if let Some(io) = err.downcast_ref::<io::Error>() {
            if matches!(
                io.kind(),
                io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::InvalidData
                    | io::ErrorKind::InvalidInput
            ) {
                break;
            }
            if crate::scan::is_download_refused(io) {
                return ReadError::CloudOnly;
            }
            return ReadError::Io(io::Error::new(io.kind(), io.to_string()));
        }
        source = err.source();
    }
    ReadError::Unimportable(Unimportable::new(UnimportableCause::Damaged, chain(e)))
}

/// An error and its sources, joined with ": ".
fn chain(e: &(dyn std::error::Error + 'static)) -> String {
    let mut out = e.to_string();
    let mut source = e.source();
    while let Some(err) = source {
        let s = err.to_string();
        if !out.ends_with(&s) {
            out.push_str(": ");
            out.push_str(&s);
        }
        source = err.source();
    }
    out
}

/// The codec a file type implies. MP3 and MP4 files are refined from their headers.
pub(crate) fn codec_name(file_type: &FileType) -> &'static str {
    match file_type {
        FileType::Aac => "AAC",
        FileType::Aiff => "PCM",
        FileType::Ape => "Monkey's Audio",
        FileType::Flac => "FLAC",
        FileType::Mpeg => "MP3",
        FileType::Mp4 => "AAC",
        FileType::Mpc => "Musepack",
        FileType::Opus => "Opus",
        FileType::Vorbis => "Vorbis",
        FileType::Speex => "Speex",
        FileType::Wav => "PCM",
        FileType::WavPack => "WavPack",
        _ => "unknown",
    }
}

#[cfg(test)]
pub(crate) mod tests;
