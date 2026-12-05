//! Conversion from a Song's channels and sample rate to the output device's.
//!
//! Resampling is band-limited (rubato's synchronous FFT resampler), and its start-up
//! delay is trimmed so that output frame `n` lines up with input time `n / out_rate`. The
//! engine relies on that to report the playing position.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler as _};

use super::decode::Format;

/// Frames per resampler call: large enough to be efficient, small enough to start fast.
const CHUNK_FRAMES: usize = 1024;

/// Converts interleaved audio in one format to another, as a stream.
pub(crate) struct Converter {
    from: Format,
    to: Format,
    remapped: Vec<f32>,
    resampler: Option<Resampler>,
}

impl Converter {
    pub fn new(from: Format, to: Format) -> Self {
        let resampler =
            (from.rate != to.rate).then(|| Resampler::new(from.rate, to.rate, to.channels));
        Self {
            from,
            to,
            remapped: Vec::new(),
            resampler,
        }
    }

    /// Whether this converter can carry on with input in `format`, and if so, switches
    /// to it. It can when the sample rate is the same: the resampler then runs on
    /// unbroken, which is what lets one Song flow into the next without a seam (only
    /// the channel mapping, which keeps no state, changes).
    pub fn continue_with(&mut self, format: Format) -> bool {
        if format.rate != self.from.rate {
            return false;
        }
        self.from = format;
        true
    }

    /// Output frames owed for the input so far but still held back in the resampler
    /// (its delay). More input or [`Converter::finish`] releases them, ahead of any
    /// output for later input.
    pub fn held_back(&self) -> u64 {
        self.resampler.as_ref().map_or(0, Resampler::held_back)
    }

    /// Converts `input` and appends the result to `out`. Some output may be held back
    /// until more input arrives or [`Converter::finish`] is called.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let Some(resampler) = &mut self.resampler else {
            remap_channels(input, self.from.channels, self.to.channels, out);
            return;
        };
        self.remapped.clear();
        remap_channels(
            input,
            self.from.channels,
            self.to.channels,
            &mut self.remapped,
        );
        resampler.process(&self.remapped, out);
    }

    /// Flushes what the resampler is holding back, at the end of a Song.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        if let Some(resampler) = &mut self.resampler {
            resampler.finish(out);
        }
    }

    /// Forgets buffered audio, after a seek.
    pub fn reset(&mut self) {
        if let Some(resampler) = &mut self.resampler {
            resampler.reset();
        }
    }
}

/// Maps interleaved frames from `in_ch` to `out_ch` channels, appending to `out`: mono
/// fans out to every channel; otherwise each output channel takes the matching input
/// channel, and extra output channels repeat the last input channel.
fn remap_channels(input: &[f32], in_ch: usize, out_ch: usize, out: &mut Vec<f32>) {
    if in_ch == out_ch {
        out.extend_from_slice(input);
        return;
    }
    for frame in input.chunks_exact(in_ch) {
        out.extend((0..out_ch).map(|c| frame[c.min(in_ch - 1)]));
    }
}

/// A streaming wrapper over rubato that accepts any amount of input per call and trims
/// the resampler's delay.
struct Resampler {
    inner: Fft<f32>,
    channels: usize,
    ratio: f64,
    /// Input not yet consumed by the resampler (interleaved).
    pending: Vec<f32>,
    scratch: Vec<f32>,
    /// Output frames still to drop from the front (the resampler's delay).
    delay_left: usize,
    frames_in: u64,
    frames_out: u64,
}

impl Resampler {
    fn new(in_rate: u32, out_rate: u32, channels: usize) -> Self {
        let inner = Fft::new(
            in_rate as usize,
            out_rate as usize,
            CHUNK_FRAMES,
            channels,
            FixedSync::Input,
        )
        .expect("valid resampler parameters");
        let delay_left = inner.output_delay();
        let scratch = vec![0.0; inner.output_frames_max() * channels];
        Self {
            inner,
            channels,
            ratio: f64::from(out_rate) / f64::from(in_rate),
            pending: Vec::new(),
            scratch,
            delay_left,
            frames_in: 0,
            frames_out: 0,
        }
    }

    fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.frames_in += (input.len() / self.channels) as u64;
        self.pending.extend_from_slice(input);
        let mut used = 0;
        loop {
            let need = self.inner.input_frames_next();
            let available = (self.pending.len() - used) / self.channels;
            if available < need {
                break;
            }
            used += self.run(used, need, None, out) * self.channels;
        }
        self.pending.drain(..used);
    }

    /// Everything the input so far implies, at the output rate.
    fn expected(&self) -> u64 {
        (self.frames_in as f64 * self.ratio).round() as u64
    }

    fn held_back(&self) -> u64 {
        self.expected().saturating_sub(self.frames_out)
    }

    fn finish(&mut self, out: &mut Vec<f32>) {
        let expected = self.expected();
        let mut first = true;
        while self.frames_out < expected {
            let partial = if first {
                self.pending.len() / self.channels
            } else {
                0
            };
            self.run(0, partial, Some(partial), out);
            first = false;
        }
        let excess = (self.frames_out - expected) as usize * self.channels;
        out.truncate(out.len() - excess);
        self.reset();
    }

    /// Runs one resampler call on `frames` pending frames starting at sample `offset`
    /// (`partial` pads with silence). Returns the input frames used.
    fn run(
        &mut self,
        offset: usize,
        frames: usize,
        partial: Option<usize>,
        out: &mut Vec<f32>,
    ) -> usize {
        let ch = self.channels;
        let input = InterleavedSlice::new(&self.pending[offset..], ch, frames)
            .expect("input slice holds the frames");
        let capacity = self.scratch.len() / ch;
        let mut output = InterleavedSlice::new_mut(&mut self.scratch[..], ch, capacity)
            .expect("output slice holds the frames");
        let indexing = Indexing {
            partial_len: partial,
            ..Indexing::new()
        };
        let (used, produced) = self
            .inner
            .process_into_buffer(&input, &mut output, Some(&indexing))
            .expect("buffers sized from the resampler");
        let drop = self.delay_left.min(produced);
        self.delay_left -= drop;
        let kept = &self.scratch[drop * ch..produced * ch];
        // `finish` trims anything past the expected length afterwards.
        self.frames_out += (produced - drop) as u64;
        out.extend_from_slice(kept);
        if partial.is_some() { frames } else { used }
    }

    fn reset(&mut self) {
        self.inner.reset();
        self.pending.clear();
        self.delay_left = self.inner.output_delay();
        self.frames_in = 0;
        self.frames_out = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, hz: f64, frames: usize, channels: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|i| {
                let v = (i as f64 / f64::from(rate) * hz * std::f64::consts::TAU).sin() as f32;
                std::iter::repeat_n(v * 0.5, channels)
            })
            .collect()
    }

    fn convert(from: Format, to: Format, input: &[f32], chunk: usize) -> Vec<f32> {
        let mut c = Converter::new(from, to);
        let mut out = Vec::new();
        for piece in input.chunks(chunk * from.channels) {
            c.process(piece, &mut out);
        }
        c.finish(&mut out);
        out
    }

    #[test]
    fn resamples_to_the_right_length_and_in_time() {
        let from = Format {
            rate: 44_100,
            channels: 2,
        };
        let to = Format {
            rate: 48_000,
            channels: 2,
        };
        let input = sine(44_100, 1_000.0, 44_100, 2);
        let out = convert(from, to, &input, 4096);

        assert_eq!(out.len() / 2, 48_000);
        // The output matches an ideal 1 kHz sine at 48 kHz: the delay is trimmed, so
        // the phase lines up, and the filter keeps the amplitude.
        let ideal = sine(48_000, 1_000.0, 48_000, 2);
        let worst = out[2000..94_000]
            .iter()
            .zip(&ideal[2000..94_000])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(worst < 1e-3, "worst error {worst}");
    }

    #[test]
    fn output_does_not_depend_on_how_input_is_chunked() {
        let from = Format {
            rate: 48_000,
            channels: 1,
        };
        let to = Format {
            rate: 44_100,
            channels: 1,
        };
        let input = sine(48_000, 440.0, 10_000, 1);
        let whole = convert(from, to, &input, 10_000);
        let pieces = convert(from, to, &input, 333);
        assert_eq!(whole.len(), pieces.len());
        assert!(whole.iter().zip(&pieces).all(|(a, b)| (a - b).abs() < 1e-6));
    }

    #[test]
    fn removes_frequencies_the_output_rate_cannot_carry() {
        // 30 kHz at 96 kHz would alias to 14.1 kHz at 44.1 kHz; a band-limited
        // resampler removes it instead.
        let from = Format {
            rate: 96_000,
            channels: 1,
        };
        let to = Format {
            rate: 44_100,
            channels: 1,
        };
        let out = convert(from, to, &sine(96_000, 30_000.0, 96_000, 1), 1000);
        let peak = out[1000..40_000].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak < 1e-3, "peak {peak}");
    }

    #[test]
    fn passes_audio_through_when_only_channels_differ() {
        let from = Format {
            rate: 44_100,
            channels: 1,
        };
        let to = Format {
            rate: 44_100,
            channels: 2,
        };
        assert_eq!(convert(from, to, &[0.1, 0.2], 10), [0.1, 0.1, 0.2, 0.2]);
    }

    #[test]
    fn remaps_surround_to_stereo() {
        let mut out = Vec::new();
        remap_channels(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 6, 2, &mut out);
        assert_eq!(out, [1.0, 2.0]);
    }

    #[test]
    fn continuing_into_the_next_song_resamples_one_unbroken_stream() {
        let mono = Format {
            rate: 44_100,
            channels: 1,
        };
        let stereo = Format {
            rate: 44_100,
            channels: 2,
        };
        let to = Format {
            rate: 48_000,
            channels: 2,
        };
        let input = sine(44_100, 440.0, 20_000, 1);
        let whole = convert(mono, to, &input, 1000);

        // The first Song ends mid-chunk; what's held back comes out with the next's.
        let (first, second) = input.split_at(12_345);
        let mut c = Converter::new(mono, to);
        let mut out = Vec::new();
        c.process(first, &mut out);
        let held = c.held_back();
        assert!(held > 0);
        assert_eq!(
            out.len() as u64 / 2 + held,
            13_437,
            "12 345 frames at 48 kHz"
        );

        // The next Song is stereo at the same rate: the resampler carries on.
        assert!(c.continue_with(stereo));
        let upmixed: Vec<f32> = second.iter().flat_map(|&s| [s, s]).collect();
        c.process(&upmixed, &mut out);
        c.finish(&mut out);
        assert_eq!(out.len(), whole.len());
        assert!(out.iter().zip(&whole).all(|(a, b)| (a - b).abs() < 1e-6));

        // A different rate can't continue.
        assert!(!c.continue_with(Format {
            rate: 48_000,
            channels: 2
        }));
    }

    #[test]
    fn nothing_is_held_back_without_resampling() {
        let f = Format {
            rate: 48_000,
            channels: 2,
        };
        let mut c = Converter::new(f, f);
        c.process(&[0.1; 64], &mut Vec::new());
        assert_eq!(c.held_back(), 0);
    }

    #[test]
    fn reset_forgets_buffered_audio() {
        let from = Format {
            rate: 44_100,
            channels: 1,
        };
        let to = Format {
            rate: 48_000,
            channels: 1,
        };
        let mut c = Converter::new(from, to);
        let mut out = Vec::new();
        c.process(&sine(44_100, 440.0, 500, 1), &mut out);
        c.reset();
        out.clear();
        c.finish(&mut out);
        assert!(out.is_empty());
    }
}
