//! A Song's waveform: how loud it is, and in which frequencies, over its whole length
//! (docs/spec/waveform.md, "Computing waveforms").
//!
//! [`waveform`] finds a file's waveform in this device's [`WaveformCache`], or analyses
//! the file and keeps the result there. Files are only ever opened for reading, and a
//! Cloud-only one is refused, never downloaded.

mod analyse;
mod cache;
#[cfg(test)]
mod tests;

use std::io::Read;
use std::path::Path;

pub use cache::WaveformCache;

use crate::app_data::now_ms;
use crate::audio_key::{AudioKeyError, audio_key};
use crate::playback::PlayerError;
use crate::scan::{forbid_downloads_on_this_thread, is_cloud_only, is_download_refused};

/// Points over a whole Song, whatever its length.
pub const POINTS: usize = 1440;
/// Bytes a point takes: its peak, then its low, mid and high levels.
const POINT_BYTES: usize = 4;

/// The version of the analysis, kept with each waveform. A change to what the bytes mean
/// or how they are computed must bump it: older waveforms then count as missing.
pub const ANALYSIS_VERSION: u32 = 1;

/// [`POINTS`] points of four bytes: peak, low, mid and high.
///
/// Each byte is the square root of a level from 0 to 1 (full scale), times 255. The
/// root gives quiet Songs enough steps to be stretched to the full height. The peak is the
/// highest sample; low, mid and high are the RMS below 200 Hz, up to 2 kHz, and above.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waveform(Vec<u8>);

impl Waveform {
    pub const BYTES: usize = POINTS * POINT_BYTES;

    /// `None` unless `bytes` is a whole waveform.
    pub fn from_bytes(bytes: Vec<u8>) -> Option<Self> {
        (bytes.len() == Self::BYTES).then_some(Self(bytes))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// Why there is no waveform.
#[derive(Debug, thiserror::Error)]
pub enum WaveformError {
    /// The Song is Cloud-only, and analysing would download it.
    #[error("the file is cloud-only")]
    CloudOnly,
    /// The caller no longer wanted it.
    #[error("the analysis was dropped")]
    Dropped,
    #[error("couldn't forbid downloads: {0}")]
    DownloadPolicy(std::io::Error),
    #[error(transparent)]
    Unreadable(#[from] PlayerError),
}

/// The waveform of the file at `path`, from the cache or a new analysis (blocking; under
/// a second for most Songs).
///
/// `wanted` is asked often. Once it is false the work stops with
/// [`WaveformError::Dropped`].
///
/// The audio key is computed from the file, not taken from the Library Database: that is
/// quick, always matches the audio about to be analysed, and needs nothing written there.
pub fn waveform(
    path: &Path,
    cache: &WaveformCache,
    wanted: &dyn Fn() -> bool,
) -> Result<Waveform, WaveformError> {
    // Held until the end: no read below may download.
    let _guard = forbid_downloads_on_this_thread().map_err(WaveformError::DownloadPolicy)?;
    refuse_cloud_only(path)?;
    if !wanted() {
        return Err(WaveformError::Dropped);
    }
    let key = match audio_key(path) {
        Ok(key) => Some(key),
        Err(AudioKeyError::Io(e)) => return Err(from_io(e)),
        // It may still play, so it may still have a waveform: just not one to keep.
        Err(AudioKeyError::Unrecognised(e)) => {
            log::debug!("the waveform of {} can't be kept: {e}", path.display());
            None
        }
    };
    if let Some(kept) = key.and_then(|key| cache.get(key, now_ms())) {
        return Ok(kept);
    }
    let waveform = analyse::analyse(path, wanted)?;
    if let Some(key) = key {
        cache.put(key, &waveform, now_ms());
    }
    Ok(waveform)
}

/// The decoder would hide why a Cloud-only file can't be read behind its own error, so
/// it is found out first: by the file's flags, then by reading a byte.
fn refuse_cloud_only(path: &Path) -> Result<(), WaveformError> {
    if is_cloud_only(path).map_err(from_io)? {
        return Err(WaveformError::CloudOnly);
    }
    let mut first = [0u8; 1];
    std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut first))
        .map(drop)
        .map_err(from_io)
}

fn from_io(e: std::io::Error) -> WaveformError {
    if is_download_refused(&e) {
        WaveformError::CloudOnly
    } else {
        PlayerError::Open(e).into()
    }
}
