//! Decoding: one Song's file to interleaved `f32` samples at the file's own rate and
//! channel count, with sample-accurate seeking.
//!
//! Symphonia does the work, plus libopus (through `symphonia-adapter-libopus`) for Opus,
//! which Symphonia doesn't decode itself. Encoder delay and padding are trimmed by the
//! decoders where the container says how much there is (MP3, Vorbis, Opus); m4a's
//! `iTunSMPB` and edit lists are left for gapless playback (#32).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase};

use super::PlayerError;

/// Every decoder Symphonia was built with, plus libopus for Opus.
fn codecs() -> &'static CodecRegistry {
    static CODECS: OnceLock<CodecRegistry> = OnceLock::new();
    CODECS.get_or_init(|| {
        let mut registry = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut registry);
        registry.register_audio_decoder::<symphonia_adapter_libopus::OpusDecoder>();
        registry
    })
}

/// A chunk of decoded audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Format {
    pub rate: u32,
    pub channels: usize,
}

/// One Song's audio, decoded packet by packet.
///
/// Opening reads the file, so on a Cloud-only Song it waits while the OS downloads it.
/// That is allowed for playback (never for scanning), but it means opening must happen
/// off the UI thread.
pub(crate) struct Decoder {
    path: PathBuf,
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
    duration: Option<Duration>,
    /// After a seek: how much decoded audio before the requested position to drop.
    skip: Duration,
    /// The reader has reached the end of the file.
    at_end: bool,
}

impl Decoder {
    pub fn open(path: &Path) -> Result<Self, PlayerError> {
        let file = std::fs::File::open(path)?;
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let format = symphonia::default::get_probe()
            .probe(
                &hint,
                stream,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|e| PlayerError::Unsupported(e.to_string()))?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or_else(|| PlayerError::Unsupported("no audio track".into()))?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or_else(|| PlayerError::Unsupported("no audio codec parameters".into()))?;
        let decoder = codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(|e| PlayerError::Unsupported(e.to_string()))?;

        let time_base = track.time_base;
        let duration = time_base
            .zip(track.duration)
            .and_then(|(tb, d)| tb.calc_duration(d))
            .map(|t| t.as_secs_f64())
            .or_else(|| {
                let rate = params.sample_rate?;
                Some(track.num_frames? as f64 / f64::from(rate))
            })
            .filter(|secs| secs.is_finite() && *secs >= 0.0)
            .map(Duration::from_secs_f64);
        let track_id = track.id;
        Ok(Self {
            path: path.to_owned(),
            format,
            decoder,
            track_id,
            time_base,
            duration,
            skip: Duration::ZERO,
            at_end: false,
        })
    }

    /// How long the Song is, when the container says.
    pub fn duration(&self) -> Option<Duration> {
        self.duration
    }

    /// Decodes the next packet, appending its samples to `out` (interleaved). Returns the
    /// samples' format, or `None` at the end of the Song.
    ///
    /// Corrupt packets are skipped. An error means the rest of the Song can't be read.
    pub fn next_chunk(&mut self, out: &mut Vec<f32>) -> Result<Option<Format>, PlayerError> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => return self.end(),
                // A chained Ogg stream changing its track list; treat it as the end.
                Err(SymphoniaError::ResetRequired) => return self.end(),
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return self.end();
                }
                Err(e) => return Err(PlayerError::Decode(e.to_string())),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            let buffer = match self.decoder.decode(&packet) {
                Ok(b) => b,
                Err(SymphoniaError::DecodeError(e)) => {
                    log::debug!("skipping a corrupt packet: {e}");
                    continue;
                }
                Err(SymphoniaError::IoError(e)) => {
                    log::debug!("skipping an unreadable packet: {e}");
                    continue;
                }
                Err(e) => return Err(PlayerError::Decode(e.to_string())),
            };
            let format = Format {
                rate: buffer.spec().rate(),
                channels: buffer.spec().channels().count().max(1),
            };
            let frames = buffer.frames();
            if frames == 0 {
                continue;
            }

            // Drop what precedes a seek target, so the Song resumes exactly there.
            let mut skip_frames = 0;
            if !self.skip.is_zero() {
                let wanted = (self.skip.as_secs_f64() * f64::from(format.rate)).round() as usize;
                skip_frames = wanted.min(frames);
                self.skip = self.skip.saturating_sub(Duration::from_secs_f64(
                    skip_frames as f64 / f64::from(format.rate),
                ));
                if skip_frames == wanted {
                    self.skip = Duration::ZERO;
                }
            }
            if skip_frames == frames {
                continue;
            }

            let start = out.len();
            out.resize(start + buffer.samples_interleaved(), 0.0);
            buffer.copy_to_slice_interleaved(&mut out[start..]);
            out.drain(start..start + skip_frames * format.channels);
            return Ok(Some(format));
        }
    }

    fn end(&mut self) -> Result<Option<Format>, PlayerError> {
        self.at_end = true;
        Ok(None)
    }

    /// Moves to `position` (clamped to the Song). The next chunk starts exactly there.
    pub fn seek(&mut self, position: Duration) -> Result<(), PlayerError> {
        if self.at_end {
            // Symphonia's MP4 reader can't seek once it has read to the end of the file
            // ("no atom pending read"), so start over from a fresh reader.
            *self = Self::open(&self.path)?;
        }
        let position = self.duration.map_or(position, |d| position.min(d));
        let time = Time::try_from_secs_f64(position.as_secs_f64())
            .ok_or_else(|| PlayerError::Seek("position out of range".into()))?;
        let seeked = self
            .format
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: Some(self.track_id),
                },
            )
            .map_err(|e| PlayerError::Seek(e.to_string()))?;
        self.decoder.reset();
        let early = seeked.required_ts.get() - seeked.actual_ts.get();
        self.skip = match self.time_base {
            Some(tb) if early > 0 => tb
                .calc_duration(symphonia::core::units::Duration::new(early as u64))
                .map(|t| Duration::from_secs_f64(t.as_secs_f64()))
                .unwrap_or_default(),
            _ => Duration::ZERO,
        };
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The fixtures' peak level: ffmpeg's sine is 1/8, less 3 dB for the stereo upmix.
    pub const FIXTURE_AMPLITUDE: f32 = 0.125 / std::f32::consts::SQRT_2;

    /// Half a second of a 440 Hz stereo sine at 44.1 kHz, in each format (see make.sh).
    pub const FIXTURES: &[&str] = &[
        "tone.mp3",
        "tone-aac.m4a",
        "tone-alac.m4a",
        "tone.flac",
        "tone.ogg",
        "tone.opus",
        "tone.wav",
        "tone.aiff",
    ];

    pub fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/audio")
            .join(name)
    }

    fn decode_all(decoder: &mut Decoder) -> (Vec<f32>, Format) {
        let mut out = Vec::new();
        let mut format = None;
        while let Some(f) = decoder.next_chunk(&mut out).unwrap() {
            format = Some(f);
        }
        (out, format.unwrap())
    }

    /// Estimates a tone's frequency from its rising crossings on the first channel, with
    /// some hysteresis so codec noise near zero doesn't count, and timed from the first
    /// crossing to the last so leading or trailing silence doesn't either.
    fn frequency(samples: &[f32], format: Format) -> f64 {
        let threshold = FIXTURE_AMPLITUDE / 2.0;
        let mut low = false;
        let mut crossings = Vec::new();
        for (i, s) in samples.iter().step_by(format.channels).enumerate() {
            if *s < -threshold {
                low = true;
            } else if *s > threshold && low {
                low = false;
                crossings.push(i);
            }
        }
        let (first, last) = (crossings[0], crossings[crossings.len() - 1]);
        (crossings.len() - 1) as f64 / ((last - first) as f64 / f64::from(format.rate))
    }

    #[test]
    fn decodes_every_supported_format() {
        for name in FIXTURES {
            let mut decoder =
                Decoder::open(&fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let duration = decoder
                .duration()
                .unwrap_or_else(|| panic!("{name}: no duration"));
            assert!(
                (duration.as_secs_f64() - 0.5).abs() < 0.06,
                "{name}: duration {duration:?}"
            );

            let (samples, format) = decode_all(&mut decoder);
            assert_eq!(format.channels, 2, "{name}");
            let seconds = samples.len() as f64 / 2.0 / f64::from(format.rate);
            // m4a keeps the AAC encoder's priming frames until gapless playback (#32).
            assert!((seconds - 0.5).abs() < 0.06, "{name}: decoded {seconds} s");
            let hz = frequency(&samples, format);
            assert!((hz - 440.0).abs() < 15.0, "{name}: {hz} Hz");
        }
    }

    #[test]
    fn seeks_to_the_requested_position_in_every_format() {
        for name in FIXTURES {
            let mut whole = Decoder::open(&fixture(name)).unwrap();
            let (all, format) = decode_all(&mut whole);

            let mut decoder = Decoder::open(&fixture(name)).unwrap();
            decoder.seek(Duration::from_millis(300)).unwrap();
            let (rest, _) = decode_all(&mut decoder);

            let total = all.len() / format.channels;
            let left = rest.len() / format.channels;
            let expected = total - (0.3 * f64::from(format.rate)) as usize;
            let error = left.abs_diff(expected) as f64 / f64::from(format.rate);
            assert!(
                error < 0.03,
                "{name}: {left} frames left, expected {expected}"
            );
        }
    }

    #[test]
    fn seeks_back_after_reaching_the_end_in_every_format() {
        for name in FIXTURES {
            let mut decoder = Decoder::open(&fixture(name)).unwrap();
            decode_all(&mut decoder);
            decoder.seek(Duration::from_millis(100)).unwrap();
            let (rest, format) = decode_all(&mut decoder);
            let seconds = rest.len() as f64 / 2.0 / f64::from(format.rate);
            assert!(seconds > 0.35, "{name}: {seconds} s after seeking back");
        }
    }

    #[test]
    fn rejects_a_file_that_is_not_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fake.mp3");
        std::fs::write(&path, b"definitely not audio").unwrap();
        assert!(matches!(
            Decoder::open(&path),
            Err(PlayerError::Unsupported(_))
        ));
    }

    #[test]
    fn a_missing_file_is_an_open_error() {
        assert!(matches!(
            Decoder::open(Path::new("/nonexistent/song.flac")),
            Err(PlayerError::Open(_))
        ));
    }
}
