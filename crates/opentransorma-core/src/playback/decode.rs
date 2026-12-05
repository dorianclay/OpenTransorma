//! Decoding: one Song's file to interleaved `f32` samples at the file's own rate and
//! channel count, with sample-accurate seeking.
//!
//! Symphonia does the work, plus libopus (through `symphonia-adapter-libopus`) for Opus,
//! which Symphonia doesn't decode itself. Encoder delay and padding are trimmed, so that
//! consecutive Songs of an album join without a gap: Symphonia trims MP3 (from the
//! LAME/Xing header), Vorbis and Opus itself; for m4a we read `iTunSMPB` or the edit
//! list ourselves (see [`super::gapless`]) and trim here.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions, well_known};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase};

use super::gapless;
use super::{PlayerError, StreamInfo};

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
    info: StreamInfo,
    /// After a seek: how much decoded audio before the requested position to drop.
    skip: Duration,
    /// Encoder delay and real length in decoded frames, when the decoder doesn't trim
    /// them itself (m4a).
    trim_delay: u64,
    trim_length: Option<u64>,
    /// The sample rate `trim_delay` and `trim_length` are counted in.
    trim_rate: u32,
    /// Encoder delay frames still to drop from the front.
    drop_front: u64,
    /// Frames of real audio still to come, when the file says how many (m4a); the rest
    /// is encoder padding.
    left: Option<u64>,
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
        let mpeg_layer = match params.codec {
            well_known::CODEC_ID_MP1 => Some("MP1"),
            well_known::CODEC_ID_MP2 => Some("MP2"),
            well_known::CODEC_ID_MP3 => Some("MP3"),
            _ => None,
        };
        let sample_rate = params.sample_rate;
        let channels = params
            .channels
            .as_ref()
            .and_then(|c| u8::try_from(c.count()).ok());

        let is_mp4 = format.format_info().short_name == "isomp4";
        let trim = match params.sample_rate {
            Some(rate) if is_mp4 => mp4_trim(path).map(|t| (rate, t.in_frames(rate))),
            _ => None,
        };
        let (trim_rate, (trim_delay, trim_length)) = trim.unwrap_or((1, (0, None)));
        let duration = match trim_length {
            Some(frames) => Some(Duration::from_secs_f64(
                frames as f64 / f64::from(trim_rate),
            )),
            None => duration,
        };
        Ok(Self {
            path: path.to_owned(),
            format,
            decoder,
            track_id,
            time_base,
            duration,
            info: StreamInfo {
                mpeg_layer,
                sample_rate,
                channels,
                duration,
            },
            skip: Duration::ZERO,
            trim_delay,
            trim_length,
            trim_rate,
            drop_front: trim_delay,
            left: trim_length,
        })
    }

    /// What the headers say about the stream.
    pub fn info(&self) -> StreamInfo {
        self.info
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
            if self.left == Some(0) {
                // The rest is encoder padding.
                return self.end();
            }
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

            // Drop the encoder's delay.
            let front = self.drop_front.min(frames as u64) as usize;
            self.drop_front -= front as u64;

            // Drop what precedes a seek target, so the Song resumes exactly there.
            let mut skip_frames = 0;
            if !self.skip.is_zero() {
                let wanted = (self.skip.as_secs_f64() * f64::from(format.rate)).round() as usize;
                skip_frames = wanted.min(frames - front);
                self.skip = self.skip.saturating_sub(Duration::from_secs_f64(
                    skip_frames as f64 / f64::from(format.rate),
                ));
                if skip_frames == wanted {
                    self.skip = Duration::ZERO;
                }
            }
            let drop = front + skip_frames;

            // Keep only real audio, not the encoder's padding.
            let mut keep = frames - drop;
            if let Some(left) = &mut self.left {
                keep = keep.min(usize::try_from(*left).unwrap_or(usize::MAX));
                *left -= keep as u64;
            }
            if keep == 0 {
                continue;
            }

            let start = out.len();
            out.resize(start + buffer.samples_interleaved(), 0.0);
            buffer.copy_to_slice_interleaved(&mut out[start..]);
            out.truncate(start + (drop + keep) * format.channels);
            out.drain(start..start + drop * format.channels);
            return Ok(Some(format));
        }
    }

    fn end(&self) -> Result<Option<Format>, PlayerError> {
        Ok(None)
    }

    /// Moves to `position` (clamped to the Song). The next chunk starts exactly there.
    pub fn seek(&mut self, position: Duration) -> Result<(), PlayerError> {
        // Start over from a fresh reader: Symphonia's readers don't reliably seek back
        // over audio already read (MP4 can't once it has read to the end of the file,
        // "no atom pending read"; FLAC can land far past the target). The start needs
        // no seek at all, which also keeps the encoder delay trimmed exactly.
        *self = Self::open(&self.path)?;
        if position.is_zero() {
            return Ok(());
        }
        let position = self.duration.map_or(position, |d| position.min(d));
        // The container's timestamps count the encoder delay that we trim.
        let rate = f64::from(self.trim_rate);
        let delay = self.trim_delay as f64 / rate;
        let time = Time::try_from_secs_f64(position.as_secs_f64() + delay)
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
        self.drop_front = 0;
        let done = (position.as_secs_f64() * rate).round() as u64;
        self.left = self.trim_length.map(|l| l.saturating_sub(done));
        Ok(())
    }
}

/// An m4a file's encoder delay and padding. Failing to read them only costs a gap.
fn mp4_trim(path: &Path) -> Option<gapless::Trim> {
    let file = std::fs::File::open(path).ok()?;
    match gapless::mp4_trim(&mut std::io::BufReader::new(file)) {
        Ok(trim) => trim,
        Err(e) => {
            log::debug!("no gapless info in {}: {e}", path.display());
            None
        }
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

    /// Pairs of Songs that split one second of a mono 440 Hz sine at frame
    /// [`GAPLESS_SPLIT`] (see make.sh), by how the format marks its delay and padding,
    /// with how far from the sine the audio may stray around the join.
    pub const GAPLESS_PAIRS: &[(&str, &str, f32)] = &[
        // LAME/Xing header, trimmed by Symphonia.
        ("gapless-a.mp3", "gapless-b.mp3", 0.02),
        // An edit list (ffmpeg). ffmpeg's own AAC encoder starts every file with a
        // short transient that its own decoder reproduces too (about 0.11 here), so
        // only alignment and continuity are checked tightly for this pair.
        ("gapless-a.m4a", "gapless-b.m4a", 0.15),
        // iTunSMPB (Apple's encoder).
        ("gapless-itunes-a.m4a", "gapless-itunes-b.m4a", 0.02),
        // Nothing to trim.
        ("gapless-a.flac", "gapless-b.flac", 0.02),
    ];
    pub const GAPLESS_SPLIT: usize = 26_583;

    /// Frame `i` of the sine the gapless pairs were cut from, at `rate`.
    pub fn gapless_sine(i: usize, rate: u32) -> f32 {
        (0.125 * (i as f64 / f64::from(rate) * 440.0 * std::f64::consts::TAU).sin()) as f32
    }

    /// The largest difference between `mono` shifted by `shift` frames and the sine,
    /// over `range`.
    fn worst_error(mono: &[f32], rate: u32, range: std::ops::Range<usize>, shift: i64) -> f32 {
        range
            .map(|i| (mono[i] - gapless_sine((i as i64 + shift) as usize, rate)).abs())
            .fold(0.0, f32::max)
    }

    /// Checks that `mono`, whose frame `i` should be frame `i` of the sine at `rate`,
    /// carries on across the join at frame `join`: nothing inserted or lost (the sine
    /// stays in phase on both sides), no run of silence, and no jump beyond `tolerance`.
    pub fn assert_rejoins(name: &str, mono: &[f32], rate: u32, join: usize, tolerance: f32) {
        // A frame of misalignment shows as an error of about 0.008 (the sine's step).
        for side in [join - 2000..join - 1000, join + 1000..join + 2000] {
            let aligned = worst_error(mono, rate, side.clone(), 0);
            assert!(aligned < 0.01, "{name}: error {aligned} in {side:?}");
            for shift in [-2, -1, 1, 2] {
                let shifted = worst_error(mono, rate, side.clone(), shift);
                assert!(shifted > aligned, "{name}: {shift} frames off in {side:?}");
            }
        }
        let near = join - 2000..join + 2000;
        let longest_silence = mono[near.clone()]
            .split(|s| s.abs() >= 1e-3)
            .map(<[f32]>::len)
            .max()
            .unwrap_or(0);
        assert!(
            longest_silence <= 2,
            "{name}: {longest_silence} silent frames"
        );
        let jump = worst_error(mono, rate, near, 0);
        assert!(jump < tolerance, "{name}: error {jump} at the join");
    }

    #[test]
    fn trims_delay_and_padding_so_split_songs_rejoin() {
        for (a, b, tolerance) in GAPLESS_PAIRS {
            let (first, format) = decode_all(&mut Decoder::open(&fixture(a)).unwrap());
            let (second, _) = decode_all(&mut Decoder::open(&fixture(b)).unwrap());
            assert_eq!((format.rate, format.channels), (44_100, 1), "{a}");
            assert_eq!(first.len(), GAPLESS_SPLIT, "{a}: frames");
            assert_eq!(second.len(), 44_100 - GAPLESS_SPLIT, "{b}: frames");

            let joined = [first, second].concat();
            assert_rejoins(a, &joined, 44_100, GAPLESS_SPLIT, *tolerance);
            let inside = worst_error(&joined, 44_100, 2000..GAPLESS_SPLIT - 2000, 0);
            assert!(inside < 0.01, "{a}: error {inside} inside the Song");
        }
    }

    #[test]
    fn seeks_from_after_the_encoder_delay() {
        for name in [
            "gapless-b.m4a",
            "gapless-itunes-b.m4a",
            "gapless-b.flac",
            "gapless-b.mp3",
        ] {
            let mut decoder = Decoder::open(&fixture(name)).unwrap();
            let length = 44_100 - GAPLESS_SPLIT;
            let duration = decoder.duration().unwrap().as_secs_f64();
            assert!((duration - length as f64 / 44_100.0).abs() < 1e-6, "{name}");

            decoder.seek(Duration::from_millis(100)).unwrap();
            let (rest, _) = decode_all(&mut decoder);
            assert_eq!(rest.len(), length - 4410, "{name}: frames after the seek");
            // In phase with the sine at the same point.
            let offset = GAPLESS_SPLIT + 4410;
            let worst = (2000..rest.len() - 2000)
                .map(|i| (rest[i] - gapless_sine(offset + i, 44_100)).abs())
                .fold(0.0, f32::max);
            assert!(worst < 0.01, "{name}: error {worst} after the seek");
        }
    }

    #[test]
    fn seeks_back_over_audio_already_read_in_every_format() {
        let names = FIXTURES
            .iter()
            .chain(GAPLESS_PAIRS.iter().map(|(_, b, _)| b));
        for name in names {
            let (all, format) = decode_all(&mut Decoder::open(&fixture(name)).unwrap());
            let total = all.len() / format.channels;
            for target in [Duration::ZERO, Duration::from_millis(50)] {
                let mut decoder = Decoder::open(&fixture(name)).unwrap();
                for _ in 0..4 {
                    decoder.next_chunk(&mut Vec::new()).unwrap();
                }
                decoder.seek(target).unwrap();
                let (rest, _) = decode_all(&mut decoder);
                let left = rest.len() / format.channels;
                let expected = total - (target.as_secs_f64() * f64::from(format.rate)) as usize;
                if target.is_zero() {
                    assert_eq!(left, total, "{name}: back to the start");
                } else {
                    let error = left.abs_diff(expected) as f64 / f64::from(format.rate);
                    assert!(
                        error < 0.03,
                        "{name}: {left} frames left, expected {expected}"
                    );
                }
            }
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
