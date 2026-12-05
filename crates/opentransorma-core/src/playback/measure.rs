//! EBU R128 loudness measurement of a whole Song (integrated loudness and true peak),
//! for Songs without ReplayGain tags. The file is only ever opened for reading.

use std::io::Read;
use std::path::Path;

use ebur128::{EbuR128, Mode};
use serde::Serialize;

use super::PlayerError;
use super::decode::{Decoder, Format};
use crate::scan::{forbid_downloads_on_this_thread, is_download_refused};

/// The quietest integrated loudness recorded. EBU R128's absolute gate is -70 LUFS, so
/// a silent Song measures as -∞; it is stored as this instead.
pub const SILENCE_LUFS: f64 = -70.0;
/// The true peak recorded for digital silence (which has none).
const SILENCE_DBTP: f64 = -120.0;

/// A Song's measured loudness.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Measurement {
    /// Integrated loudness, in LUFS.
    pub loudness_lufs: f64,
    /// The highest true peak over all channels, in dBTP (0 is full scale).
    pub true_peak_dbtp: f64,
}

#[derive(Debug, thiserror::Error)]
pub enum MeasureError {
    /// The Song is cloud-only, and measuring would download it.
    #[error("the file is cloud-only")]
    CloudOnly,
    #[error(transparent)]
    Unreadable(#[from] PlayerError),
    #[error("loudness measurement failed: {0}")]
    Measurement(String),
}

/// Measures the file at `path` (blocking; seconds for a long Song).
///
/// Downloads are forbidden on this thread while it runs: a cloud-only file fails with
/// [`MeasureError::CloudOnly`] instead of being downloaded.
pub fn measure_loudness(path: &Path) -> Result<Measurement, MeasureError> {
    let guard = forbid_downloads_on_this_thread();
    if let Err(e) = &guard {
        log::warn!("couldn't forbid downloads on the measuring thread: {e}");
    }
    // Reading the first byte is where a cloud-only file is refused; the decoder would
    // hide the reason behind its own error.
    let mut first = [0u8; 1];
    match std::fs::File::open(path).and_then(|mut f| f.read(&mut first)) {
        Ok(_) => {}
        Err(e) if is_download_refused(&e) => return Err(MeasureError::CloudOnly),
        Err(e) => return Err(PlayerError::Open(e).into()),
    }
    let mut decoder = Decoder::open(path)?;
    let mut meter: Option<(EbuR128, Format)> = None;
    let mut samples = Vec::new();
    let err = |e: ebur128::Error| MeasureError::Measurement(e.to_string());
    loop {
        samples.clear();
        let Some(format) = decoder.next_chunk(&mut samples)? else {
            break;
        };
        match &mut meter {
            Some((_, f)) if *f == format => {}
            Some((m, f)) => {
                m.change_parameters(format.channels as u32, format.rate)
                    .map_err(err)?;
                *f = format;
            }
            None => {
                let m = EbuR128::new(
                    format.channels as u32,
                    format.rate,
                    Mode::I | Mode::TRUE_PEAK,
                )
                .map_err(err)?;
                meter = Some((m, format));
            }
        }
        let (m, _) = meter.as_mut().expect("just set");
        m.add_frames_f32(&samples).map_err(err)?;
    }
    drop(guard);
    let Some((meter, format)) = meter else {
        return Err(MeasureError::Unreadable(PlayerError::Decode(
            "no audio".into(),
        )));
    };
    summarize(&meter, format.channels)
}

fn summarize(meter: &EbuR128, channels: usize) -> Result<Measurement, MeasureError> {
    let err = |e: ebur128::Error| MeasureError::Measurement(e.to_string());
    let loudness = meter.loudness_global().map_err(err)?;
    let mut peak = 0f64;
    for c in 0..channels {
        peak = peak.max(meter.true_peak(c as u32).map_err(err)?);
    }
    let loudness_lufs = if loudness.is_finite() {
        loudness.max(SILENCE_LUFS)
    } else {
        SILENCE_LUFS
    };
    let true_peak_dbtp = if peak > 0.0 {
        20.0 * peak.log10()
    } else {
        SILENCE_DBTP
    };
    Ok(Measurement {
        loudness_lufs,
        true_peak_dbtp,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::playback::decode::tests::fixture;
    use crate::playback::test_support::write_wav;

    /// The integrated loudness of interleaved samples.
    pub fn lufs_of(samples: &[f32], format: Format) -> f32 {
        let mut m = EbuR128::new(format.channels as u32, format.rate, Mode::I).unwrap();
        m.add_frames_f32(samples).unwrap();
        m.loudness_global().unwrap() as f32
    }

    fn contents(path: &Path) -> (Vec<u8>, std::time::SystemTime) {
        (
            std::fs::read(path).unwrap(),
            std::fs::metadata(path).unwrap().modified().unwrap(),
        )
    }

    #[test]
    fn measures_a_generated_tone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        // A 440 Hz sine at half scale, in stereo: about -6.7 LUFS.
        write_wav(&path, 48_000, 2, 3.0);
        let m = measure_loudness(&path).unwrap();
        assert!((m.loudness_lufs + 6.7).abs() < 0.5, "{m:?}");
        // Peak at half scale: -6 dBTP.
        assert!((m.true_peak_dbtp + 6.0).abs() < 0.3, "{m:?}");
    }

    #[test]
    fn measuring_never_modifies_the_file() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["tone.flac", "tone.mp3", "tone-aac.m4a", "tone.ogg"] {
            let path = dir.path().join(name);
            std::fs::copy(fixture(name), &path).unwrap();
            let before = contents(&path);
            measure_loudness(&path).unwrap();
            assert!(contents(&path) == before, "{name} changed");
        }
    }

    #[test]
    fn a_file_that_is_not_audio_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.mp3");
        std::fs::write(&path, b"not audio").unwrap();
        assert!(matches!(
            measure_loudness(&path),
            Err(MeasureError::Unreadable(_))
        ));
    }
}
