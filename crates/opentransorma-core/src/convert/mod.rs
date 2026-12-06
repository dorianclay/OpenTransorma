//! Converting a file to FLAC, AAC or ALAC, for Import (docs/spec/import.md,
//! "Converting").
//!
//! [`convert`] decodes the source with Symphonia and encodes it into a new file:
//!
//! - **FLAC** on every system, in pure Rust (`flacenc`): bit-exact, at the source's
//!   sample rate, channels and bit depth (8 to 24 bits). Floating-point audio is
//!   quantized to 24 bits.
//! - **AAC** (AAC-LC in an `.m4a`) with the system's encoder: AudioToolbox on macOS,
//!   Media Foundation on Windows. Not offered on Linux.
//! - **ALAC** (Apple Lossless in an `.m4a`) on macOS, through AudioToolbox.
//!
//! Only lossless sources are converted (PCM in WAV or AIFF, FLAC, ALAC): converting
//! lossy audio would lose quality again (to AAC) or take space for nothing (to FLAC or
//! ALAC). The Tags (every text field the tag editor knows) and the front cover are then
//! carried over with the tag writer, behind its write guard. The source is only read.

mod flac;
mod pcm;
#[cfg(test)]
mod tests;

#[cfg(target_os = "macos")]
mod apple;
#[cfg(windows)]
mod media_foundation;

use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::tags::write::{self, CoverEdit, FieldEdit, TagEdit};

/// A format files can be converted to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Flac,
    Aac,
    Alac,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Flac, Format::Aac, Format::Alac];

    /// `flac`, `aac` or `alac`.
    pub fn id(self) -> &'static str {
        match self {
            Format::Flac => "flac",
            Format::Aac => "aac",
            Format::Alac => "alac",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.id() == id)
    }

    /// The name the tag readers give its codec (`FLAC`, `AAC`, `ALAC`).
    pub fn name(self) -> &'static str {
        match self {
            Format::Flac => "FLAC",
            Format::Aac => "AAC",
            Format::Alac => "ALAC",
        }
    }

    /// The converted file's extension.
    pub fn extension(self) -> &'static str {
        match self {
            Format::Flac => "flac",
            Format::Aac | Format::Alac => "m4a",
        }
    }

    pub fn is_lossless(self) -> bool {
        self != Format::Aac
    }

    /// Whether this device can convert to it.
    pub fn is_available(self) -> bool {
        match self {
            Format::Flac => true,
            Format::Aac => cfg!(any(target_os = "macos", windows)),
            Format::Alac => cfg!(target_os = "macos"),
        }
    }
}

/// The formats this device can convert to.
pub fn available() -> Vec<Format> {
    Format::ALL
        .into_iter()
        .filter(|f| f.is_available())
        .collect()
}

/// The AAC bit rate used unless the user picks another, in kbps.
pub const AAC_DEFAULT_KBPS: u32 = 256;

/// The bit rates Windows' AAC encoder takes, in kbps.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
const WINDOWS_AAC_KBPS: [u32; 4] = [96, 128, 160, 192];

/// The AAC bit rates offered on this device, in kbps (none where AAC isn't).
pub fn aac_bit_rates() -> &'static [u32] {
    if cfg!(target_os = "macos") {
        &[128, 160, 192, 256, 320]
    } else if cfg!(windows) {
        &[128, 160, 192]
    } else {
        &[]
    }
}

/// Whether a file whose codec the tag readers name `codec` (`PCM`, `FLAC`, `MP3`…) can
/// be converted: lossless audio only.
pub fn can_convert_from(codec: Option<&str>) -> bool {
    matches!(codec, Some("PCM" | "FLAC" | "ALAC"))
}

/// Uncompressed audio (WAV, AIFF), for which FLAC is suggested.
pub fn is_uncompressed(codec: Option<&str>) -> bool {
    codec == Some("PCM")
}

/// The formats a file with `codec` can be converted to on this device: none unless it
/// is lossless, and never its own format.
pub fn targets_for(codec: Option<&str>) -> Vec<Format> {
    if !can_convert_from(codec) {
        return Vec::new();
    }
    available()
        .into_iter()
        .filter(|f| Some(f.name()) != codec)
        .collect()
}

/// How to convert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// AAC's bit rate in kbps; the nearest the encoder takes is used.
    pub aac_kbps: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            aac_kbps: AAC_DEFAULT_KBPS,
        }
    }
}

/// Stopping a conversion, and hearing how far it is.
#[derive(Clone, Copy, Default)]
pub struct Control<'a> {
    /// Set to stop: the conversion fails with [`ConvertError::Cancelled`] soon after.
    pub cancel: Option<&'a AtomicBool>,
    /// Called with the fraction done (0 to 1), now and then.
    pub progress: Option<&'a dyn Fn(f64)>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    #[error("the conversion was cancelled")]
    Cancelled,
    #[error("converting to {0} isn't available on this device")]
    NotAvailable(&'static str),
    #[error("its audio can't be read: {0}")]
    Decode(String),
    /// The audio doesn't fit the format (too many bits, too many channels).
    #[error("{0}")]
    Unsuitable(String),
    #[error("the encoder failed: {0}")]
    Encode(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// A finished conversion.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Converted {
    /// Things the user should know (float audio stored as 24-bit, Tags not carried…).
    pub notes: Vec<String>,
}

/// Progress through one conversion, in frames of the source.
pub(crate) struct Progress<'a> {
    control: Control<'a>,
    total: Option<u64>,
    /// The fraction last reported.
    last: f64,
}

impl<'a> Progress<'a> {
    fn new(control: Control<'a>, total: Option<u64>) -> Self {
        Self {
            control,
            total: total.filter(|t| *t > 0),
            last: -1.0,
        }
    }

    /// Fails if the conversion was cancelled.
    pub fn check(&self) -> Result<(), ConvertError> {
        match self.control.cancel {
            Some(cancel) if cancel.load(Ordering::Relaxed) => Err(ConvertError::Cancelled),
            _ => Ok(()),
        }
    }

    /// `done` frames are encoded. Reports each whole percent; fails if cancelled.
    pub fn report(&mut self, done: u64) -> Result<(), ConvertError> {
        self.check()?;
        if let (Some(total), Some(report)) = (self.total, self.control.progress) {
            let fraction = (done as f64 / total as f64).min(1.0);
            if fraction - self.last >= 0.01 || (fraction >= 1.0 && self.last < 1.0) {
                self.last = fraction;
                report(fraction);
            }
        }
        Ok(())
    }
}

/// Converts the lossless audio file `source` to `format` in a new file at `dest`, and
/// carries its Tags and front cover over. `dest` must not exist; it is a complete file
/// once this returns, and removed if it fails. The source is only read.
pub fn convert(
    source: &Path,
    dest: &Path,
    format: Format,
    settings: Settings,
    control: Control<'_>,
) -> Result<Converted, ConvertError> {
    if !format.is_available() {
        return Err(ConvertError::NotAvailable(format.name()));
    }
    if std::fs::symlink_metadata(dest).is_ok() {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists).into());
    }
    let result = encode(source, dest, format, settings, control).map(|mut notes| {
        notes.extend(carry_tags(source, dest));
        Converted { notes }
    });
    if result.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    result
}

fn encode(
    source: &Path,
    dest: &Path,
    format: Format,
    settings: Settings,
    control: Control<'_>,
) -> Result<Vec<String>, ConvertError> {
    let mut reader = pcm::PcmReader::open(source)?;
    let mut progress = Progress::new(control, reader.frames);
    let mut notes = Vec::new();
    if reader.float && format.is_lossless() {
        notes.push(format!(
            "Its floating-point audio is stored as {}-bit {}.",
            pcm::FLOAT_BITS,
            format.name()
        ));
    }
    if format != Format::Flac && reader.channels > 2 {
        return Err(ConvertError::Unsuitable(format!(
            "{} is offered for mono and stereo audio, and this file has {} channels",
            format.name(),
            reader.channels
        )));
    }
    match format {
        Format::Flac => {
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(dest)?;
            flac::encode(&mut reader, file, &mut progress)?;
        }
        Format::Aac | Format::Alac => {
            notes.extend(encode_m4a(
                &mut reader,
                dest,
                format,
                settings,
                &mut progress,
            )?);
        }
    }
    progress.check()?;
    Ok(notes)
}

#[cfg(target_os = "macos")]
fn encode_m4a(
    reader: &mut pcm::PcmReader,
    dest: &Path,
    format: Format,
    settings: Settings,
    progress: &mut Progress<'_>,
) -> Result<Vec<String>, ConvertError> {
    apple::encode(reader, dest, format, settings.aac_kbps, progress)
}

#[cfg(windows)]
fn encode_m4a(
    reader: &mut pcm::PcmReader,
    dest: &Path,
    format: Format,
    settings: Settings,
    progress: &mut Progress<'_>,
) -> Result<Vec<String>, ConvertError> {
    if format != Format::Aac {
        return Err(ConvertError::NotAvailable(format.name()));
    }
    let plan = WindowsAac::plan(reader.rate, settings.aac_kbps);
    let channels = u32::try_from(reader.channels).unwrap_or(2);
    let mut writer = media_foundation::AacWriter::create(dest, plan.rate, channels, plan.kbps)
        .map_err(ConvertError::Encode)?;
    encode_16(reader, plan.rate, progress, &mut |samples| {
        writer.write(samples)
    })?;
    writer.finish().map_err(ConvertError::Encode)?;
    Ok(plan.notes)
}

#[cfg(not(any(target_os = "macos", windows)))]
fn encode_m4a(
    _reader: &mut pcm::PcmReader,
    _dest: &Path,
    format: Format,
    _settings: Settings,
    _progress: &mut Progress<'_>,
) -> Result<Vec<String>, ConvertError> {
    Err(ConvertError::NotAvailable(format.name()))
}

/// What Windows' AAC encoder is given: 44.1 or 48 kHz, at one of the bit rates it takes.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
#[derive(Debug, PartialEq)]
struct WindowsAac {
    rate: u32,
    kbps: u32,
    notes: Vec<String>,
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
impl WindowsAac {
    fn plan(rate: u32, kbps: u32) -> Self {
        let mut notes = Vec::new();
        let target = match rate {
            44_100 | 48_000 => rate,
            r if r % 11_025 == 0 => 44_100,
            _ => 48_000,
        };
        if target != rate {
            notes.push(format!(
                "Resampled from {} kHz to {} kHz for Windows' AAC encoder.",
                f64::from(rate) / 1000.0,
                f64::from(target) / 1000.0
            ));
        }
        let chosen = WINDOWS_AAC_KBPS
            .into_iter()
            .filter(|k| *k <= kbps)
            .max()
            .unwrap_or(WINDOWS_AAC_KBPS[0]);
        if chosen != kbps {
            notes.push(format!(
                "Encoded at {chosen} kbps: Windows' AAC encoder takes 96 to 192 kbps."
            ));
        }
        Self {
            rate: target,
            kbps: chosen,
            notes,
        }
    }
}

/// Feeds everything `reader` holds to `sink` as interleaved 16-bit samples at `rate`
/// (resampled if the source has another rate): what Windows' AAC encoder takes.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn encode_16(
    reader: &mut pcm::PcmReader,
    rate: u32,
    progress: &mut Progress<'_>,
    sink: &mut dyn FnMut(&[i16]) -> Result<(), String>,
) -> Result<(), ConvertError> {
    use crate::playback::convert::Converter;
    use crate::playback::decode::Format as Rate;

    let channels = reader.channels;
    let scale = 1.0 / f64::from(1u32 << (reader.bits - 1));
    let mut converter = (reader.rate != rate).then(|| {
        Converter::new(
            Rate {
                rate: reader.rate,
                channels,
            },
            Rate { rate, channels },
        )
    });
    let mut pending: Vec<i32> = Vec::new();
    let mut floats: Vec<f32> = Vec::new();
    let mut resampled: Vec<f32> = Vec::new();
    let mut out: Vec<i16> = Vec::new();
    let to_16 = |s: f32| (f64::from(s) * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16;
    let mut done = 0u64;
    loop {
        progress.check()?;
        pending.clear();
        let frames = reader.read(&mut pending)?;
        out.clear();
        if frames == 0 {
            if let Some(converter) = &mut converter {
                resampled.clear();
                converter.finish(&mut resampled);
                out.extend(resampled.iter().map(|s| to_16(*s)));
                sink(&out).map_err(ConvertError::Encode)?;
            }
            return Ok(());
        }
        match &mut converter {
            Some(converter) => {
                floats.clear();
                floats.extend(pending.iter().map(|s| (f64::from(*s) * scale) as f32));
                resampled.clear();
                converter.process(&floats, &mut resampled);
                out.extend(resampled.iter().map(|s| to_16(*s)));
            }
            None => out.extend(pending.iter().map(|s| requantize_16(*s, reader.bits))),
        }
        sink(&out).map_err(ConvertError::Encode)?;
        done += frames as u64;
        progress.report(done)?;
    }
}

/// A `bits`-bit sample as a 16-bit one: rounded (and clipped) when it has more bits,
/// shifted up when it has fewer.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn requantize_16(sample: i32, bits: u32) -> i16 {
    let value = if bits > 16 {
        let shift = bits - 16;
        (i64::from(sample) + (1 << (shift - 1))) >> shift
    } else {
        i64::from(sample) << (16 - bits)
    };
    value.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16
}

// ---- Tags and cover --------------------------------------------------------------------

/// Carries `source`'s Tags (every field the tag editor may write) and front cover over
/// to `dest`, through the tag writer and its write guard. If writing them all at once
/// fails, each field and the cover are tried on their own, so one value the new format
/// can't hold doesn't cost the rest. Returns notes for the user.
fn carry_tags(source: &Path, dest: &Path) -> Vec<String> {
    let mut notes = Vec::new();
    let fields = match crate::tags::read_file(source) {
        Ok(tags) if tags.read_leniently.is_none() => fields_of(&tags),
        Ok(_) | Err(_) => {
            notes.push("Its tags couldn't be read, so none were carried over.".to_owned());
            Vec::new()
        }
    };
    let cover = front_cover(source).filter(|c| write::check_cover(c).is_ok());
    let edit = TagEdit {
        fields: fields.clone(),
        cover: cover.clone().map(CoverEdit::Replace),
    };
    if edit.fields.is_empty() && edit.cover.is_none() {
        return notes;
    }
    let Err(first) = write::write_tags(dest, &edit) else {
        return notes;
    };
    log::debug!(
        "carrying Tags over to {} at once failed: {first}",
        dest.display()
    );
    let mut missed = Vec::new();
    for field in fields {
        let one = TagEdit {
            fields: vec![field.clone()],
            cover: None,
        };
        if write::write_tags(dest, &one).is_err() {
            missed.push(field.field);
        }
    }
    if let Some(cover) = cover {
        let one = TagEdit {
            fields: Vec::new(),
            cover: Some(CoverEdit::Replace(cover)),
        };
        if write::write_tags(dest, &one).is_err() {
            missed.push("the cover".to_owned());
        }
    }
    if !missed.is_empty() {
        notes.push(format!(
            "Not carried over: {} ({first}).",
            missed.join(", ")
        ));
    }
    notes
}

/// Fields some formats hold under a name of their own, and the name the tag editor
/// shows them as (docs/spec/tag-editing.md): carried over under the latter, so the new
/// file holds them where its own format keeps them.
const ALIASES: [(&str, &str); 3] = [("YEAR", "DATE"), ("TBPM", "BPM"), ("TMPO", "BPM")];

/// The editable text fields of `tags`, each with its values, in file order. A field
/// with an alias ([`ALIASES`]: a RIFF or ID3v1 `YEAR`, an ID3 `TBPM`) takes the common
/// name, unless the file holds that one too.
fn fields_of(tags: &crate::tags::FileTags) -> Vec<FieldEdit> {
    let mut order: Vec<String> = Vec::new();
    let mut values: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let holds = |field: &str| tags.get(field).any(|v| !v.trim().is_empty());
    for value in &tags.values {
        let field = match ALIASES.iter().find(|(alias, _)| *alias == value.field) {
            Some((_, common)) if holds(common) => continue,
            Some((_, common)) => common,
            None => value.field.as_str(),
        };
        if !write::is_editable_field(field) || value.value.trim().is_empty() {
            continue;
        }
        let entry = values.entry(field.to_owned()).or_insert_with(|| {
            order.push(field.to_owned());
            Vec::new()
        });
        if !entry.contains(&value.value) {
            entry.push(value.value.clone());
        }
    }
    order
        .into_iter()
        .map(|field| FieldEdit {
            values: values.remove(&field).unwrap_or_default(),
            field,
            expected: None,
        })
        .collect()
}

/// The front cover's bytes (else the first picture's), when the file has one.
fn front_cover(path: &Path) -> Option<Vec<u8>> {
    use lofty::picture::PictureType;
    use lofty::prelude::*;
    let file = lofty::probe::Probe::open(path)
        .ok()?
        .options(
            lofty::config::ParseOptions::new()
                .read_properties(false)
                .max_junk_bytes(crate::tags::MAX_JUNK_BYTES),
        )
        .guess_file_type()
        .ok()?
        .read()
        .ok()?;
    let pictures = || file.tags().iter().flat_map(|t| t.pictures());
    let picture = pictures()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures().next())?;
    Some(picture.data().to_vec())
}
