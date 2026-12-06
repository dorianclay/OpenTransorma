//! Reading a lossless file's audio as integer samples, exactly as stored.
//!
//! Symphonia decodes PCM (WAV, AIFF), FLAC and ALAC to integers scaled to the full range
//! of the buffer's sample type (a 16-bit sample `s` arrives as `s << 16` in an `i32`).
//! Shifting back by `32 - bits` gives the stored value, bit for bit. Floating-point
//! PCM is quantized to 24-bit integers (rounded, clipped at full scale): the encoders
//! here take integers, and 24 bits is more than any converter or ear resolves.

use std::path::Path;

use symphonia::core::audio::GenericAudioBufferRef;
use symphonia::core::audio::sample::SampleFormat;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions, well_known};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

use super::ConvertError;

/// The bits floating-point audio is quantized to.
pub(crate) const FLOAT_BITS: u32 = 24;

/// One file's audio, decoded packet by packet into interleaved integers.
pub(crate) struct PcmReader {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    pub rate: u32,
    pub channels: usize,
    /// The bits of each sample handed out (right-aligned in an `i32`).
    pub bits: u32,
    /// The source holds floating-point samples (quantized to [`FLOAT_BITS`]).
    pub float: bool,
    /// How many frames the container says there are.
    pub frames: Option<u64>,
    scratch: Vec<f64>,
}

fn decode_error(e: impl std::fmt::Display) -> ConvertError {
    ConvertError::Decode(e.to_string())
}

impl PcmReader {
    pub fn open(path: &Path) -> Result<Self, ConvertError> {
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
            .map_err(decode_error)?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or_else(|| decode_error("it has no audio track"))?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or_else(|| decode_error("its audio format isn't known"))?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(decode_error)?;
        let rate = params
            .sample_rate
            .filter(|r| *r > 0)
            .ok_or_else(|| decode_error("its sample rate isn't known"))?;
        let channels = params
            .channels
            .as_ref()
            .map(|c| c.count())
            .filter(|c| *c > 0)
            .ok_or_else(|| decode_error("its channels aren't known"))?;
        let float = matches!(
            params.sample_format,
            Some(SampleFormat::F32 | SampleFormat::F64)
        ) || (well_known::CODEC_ID_PCM_F32LE..=well_known::CODEC_ID_PCM_F64BE_PLANAR)
            .contains(&params.codec);
        let bits = if float {
            FLOAT_BITS
        } else {
            params
                .bits_per_sample
                .or(match params.sample_format {
                    Some(SampleFormat::U8 | SampleFormat::S8) => Some(8),
                    Some(SampleFormat::U16 | SampleFormat::S16) => Some(16),
                    Some(SampleFormat::U24 | SampleFormat::S24) => Some(24),
                    Some(SampleFormat::U32 | SampleFormat::S32) => Some(32),
                    _ => None,
                })
                // ALAC in an m4a says it in its own header, which the tag reader reads.
                .or_else(|| {
                    crate::tags::read_file(path)
                        .ok()?
                        .properties
                        .bit_depth
                        .map(u32::from)
                })
                .filter(|b| (1..=32).contains(b))
                .ok_or_else(|| decode_error("its bit depth isn't known"))?
        };
        Ok(Self {
            track_id: track.id,
            frames: track.num_frames,
            format,
            decoder,
            rate,
            channels,
            bits,
            float,
            scratch: Vec::new(),
        })
    }

    /// Decodes the next packet and appends its samples (interleaved) to `out`. Returns
    /// how many frames were appended; 0 at the end.
    pub fn read(&mut self, out: &mut Vec<i32>) -> Result<usize, ConvertError> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) | Err(SymphoniaError::ResetRequired) => return Ok(0),
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(0);
                }
                Err(e) => return Err(decode_error(e)),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            // Unlike playback, a damaged packet isn't skipped: the copy must be whole.
            let buffer = self.decoder.decode(&packet).map_err(decode_error)?;
            let frames = buffer.frames();
            if frames == 0 {
                continue;
            }
            let channels = buffer.spec().channels().count();
            if channels != self.channels {
                return Err(decode_error("its channel count changes partway"));
            }
            let start = out.len();
            let len = buffer.samples_interleaved();
            match &buffer {
                GenericAudioBufferRef::F32(_) | GenericAudioBufferRef::F64(_) => {
                    if !self.float {
                        return Err(decode_error("its sample format changes partway"));
                    }
                    self.scratch.resize(len, 0.0);
                    buffer.copy_to_slice_interleaved(&mut self.scratch[..]);
                    let full = f64::from(1u32 << (FLOAT_BITS - 1));
                    out.extend(self.scratch.iter().map(|s| {
                        // Rounded, clipped to the integer range.
                        (s * full).round().clamp(-full, full - 1.0) as i32
                    }));
                }
                _ => {
                    if self.float {
                        return Err(decode_error("its sample format changes partway"));
                    }
                    out.resize(start + len, 0);
                    buffer.copy_to_slice_interleaved(&mut out[start..]);
                    let shift = 32 - self.bits;
                    if shift > 0 {
                        for s in &mut out[start..] {
                            *s >>= shift;
                        }
                    }
                }
            }
            return Ok(frames);
        }
    }
}
