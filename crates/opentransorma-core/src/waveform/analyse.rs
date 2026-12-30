//! Turning a Song's audio into a [`Waveform`].
//!
//! Every sample goes through filters that split it into three bands, and is gathered
//! into short slices. The slices become [`POINTS`] points at the end, so the Song's
//! length needn't be known beforehand.

use std::f32::consts::{FRAC_1_SQRT_2, PI};
use std::path::Path;

use super::{POINT_BYTES, POINTS, Waveform, WaveformError};
use crate::playback::PlayerError;
use crate::playback::decode::{Decoder, Format};

/// Low is below the first, high above the second, mid between.
const BAND_EDGES_HZ: [f32; 2] = [200.0, 2000.0];
const SLICES_PER_SECOND: u32 = 100;
/// A filter's memory below this is nothing (-300 dB). Left to fade further, it becomes
/// numbers so small that some processors compute with them many times slower.
const NOTHING: f32 = 1e-15;

/// Decodes the whole file at `path`, asking `wanted` before each packet.
pub(super) fn analyse(path: &Path, wanted: &dyn Fn() -> bool) -> Result<Waveform, WaveformError> {
    let mut decoder = Decoder::open(path)?;
    let mut bands = Bands::default();
    let mut samples = Vec::new();
    loop {
        if !wanted() {
            return Err(WaveformError::Dropped);
        }
        samples.clear();
        let Some(format) = decoder.next_chunk(&mut samples)? else {
            break;
        };
        bands.add(&samples, format);
    }
    let slices_per_second = bands.slices_per_second();
    let slices = bands.finish();
    if slices.is_empty() {
        return Err(PlayerError::Decode("no audio".into()).into());
    }
    // Spread over the length the player goes by, so a point is where seeking lands even
    // when the audio ends before or after its header says.
    let length = decoder
        .duration()
        .map(|d| d.as_secs_f64() * slices_per_second)
        .filter(|&slices| slices > 0.0);
    Ok(to_points(&slices, length))
}

/// A short stretch of the Song.
#[derive(Debug, Clone, Copy, Default)]
struct Slice {
    peak: f32,
    /// The sum of the squared samples in each band, over every channel.
    energy: [f32; 3],
    /// The number of samples in the sums.
    samples: u32,
    /// How much of a whole slice it covers: less than 1 at the Song's end.
    filled: f32,
}

#[derive(Default)]
struct Bands {
    format: Option<Format>,
    channels: Vec<Channel>,
    slices: Vec<Slice>,
    current: Slice,
    frames: u32,
    frames_per_slice: u32,
}

impl Bands {
    fn add(&mut self, samples: &[f32], format: Format) {
        if self.format != Some(format) {
            self.end_slice();
            self.format = Some(format);
            self.frames_per_slice = (format.rate / SLICES_PER_SECOND).max(1);
            self.channels = vec![Channel::new(format.rate); format.channels];
        }
        for frame in samples.chunks_exact(format.channels) {
            // Every channel by itself: in a mix of them, sound that is opposite in two
            // would vanish.
            for (&sample, channel) in frame.iter().zip(&mut self.channels) {
                // A damaged file may hold NaN, which the filters would never get rid of.
                let sample = if sample.is_finite() { sample } else { 0.0 };
                self.current.peak = self.current.peak.max(sample.abs());
                let bands = channel.split(sample);
                for (energy, band) in self.current.energy.iter_mut().zip(bands) {
                    *energy += band * band;
                }
            }
            self.current.samples += format.channels as u32;
            self.frames += 1;
            if self.frames == self.frames_per_slice {
                self.end_slice();
            }
        }
    }

    fn end_slice(&mut self) {
        if self.frames == 0 {
            return;
        }
        self.current.filled = self.frames as f32 / self.frames_per_slice as f32;
        self.slices.push(std::mem::take(&mut self.current));
        self.frames = 0;
        self.channels.iter_mut().for_each(Channel::settle);
    }

    /// Not quite [`SLICES_PER_SECOND`] at rates it doesn't divide.
    fn slices_per_second(&self) -> f64 {
        self.format.map_or(f64::from(SLICES_PER_SECOND), |f| {
            f64::from(f.rate) / f64::from(self.frames_per_slice)
        })
    }

    fn finish(mut self) -> Vec<Slice> {
        self.end_slice();
        self.slices
    }
}

/// The filters for one channel: two in a row per band edge and side, 24 dB per octave.
#[derive(Debug, Clone)]
struct Channel {
    low: [Biquad; 2],
    mid: [Biquad; 4],
    high: [Biquad; 2],
}

impl Channel {
    fn new(rate: u32) -> Self {
        let [low, high] = BAND_EDGES_HZ;
        let below = |hz| Biquad::new(Pass::Low, hz, rate);
        let above = |hz| Biquad::new(Pass::High, hz, rate);
        Self {
            low: [below(low); 2],
            mid: [above(low), above(low), below(high), below(high)],
            high: [above(high); 2],
        }
    }

    fn split(&mut self, x: f32) -> [f32; 3] {
        let through = |filters: &mut [Biquad]| filters.iter_mut().fold(x, |x, f| f.run(x));
        [
            through(&mut self.low),
            through(&mut self.mid),
            through(&mut self.high),
        ]
    }

    fn settle(&mut self) {
        let filters = self.low.iter_mut().chain(&mut self.mid);
        for memory in filters.chain(&mut self.high).flat_map(|f| &mut f.memory) {
            if memory.abs() < NOTHING {
                *memory = 0.0;
            }
        }
    }
}

enum Pass {
    Low,
    High,
}

/// A second-order Butterworth filter, by the formulas of the Audio EQ Cookbook
/// (Robert Bristow-Johnson), in transposed direct form II.
#[derive(Debug, Clone, Copy)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    memory: [f32; 2],
}

impl Biquad {
    fn new(pass: Pass, hz: f32, rate: u32) -> Self {
        let rate = rate.max(1) as f32;
        // The formulas hold below half the sample rate.
        let angle = 2.0 * PI * hz.min(rate * 0.45) / rate;
        let (sin, cos) = angle.sin_cos();
        let alpha = sin * FRAC_1_SQRT_2;
        let (outer, inner) = match pass {
            Pass::Low => ((1.0 - cos) / 2.0, 1.0 - cos),
            Pass::High => ((1.0 + cos) / 2.0, -(1.0 + cos)),
        };
        let a0 = 1.0 + alpha;
        Self {
            b: [outer / a0, inner / a0, outer / a0],
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
            memory: [0.0; 2],
        }
    }

    fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.memory[0];
        self.memory[0] = self.b[1] * x - self.a[0] * y + self.memory[1];
        self.memory[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// Spreads the slices over the Song's points: the highest peak and the mean energy of the
/// slices each point covers (at least one, so a very short Song fills every point too).
/// `length` is the Song's, in slices, where its header says.
fn to_points(slices: &[Slice], length: Option<f64>) -> Waveform {
    // Every slice but the last is whole (or, where the format changes, nearly so).
    let last = slices.last().map_or(0.0, |s| f64::from(s.filled));
    let decoded = (slices.len() - 1) as f64 + last;
    let per_point = length.unwrap_or(decoded) / POINTS as f64;
    let mut bytes = Vec::with_capacity(POINTS * POINT_BYTES);
    for point in 0..POINTS {
        let from = (point as f64 * per_point) as usize;
        let to = (((point + 1) as f64 * per_point).ceil() as usize).max(from + 1);
        // Past the end of the audio there is silence.
        let from = from.min(slices.len());
        let covered = &slices[from..to.min(slices.len())];
        let peak = covered.iter().fold(0f32, |peak, s| peak.max(s.peak));
        let samples: f32 = covered.iter().map(|s| s.samples as f32).sum();
        bytes.push(to_byte(peak));
        for band in 0..3 {
            let energy: f32 = covered.iter().map(|s| s.energy[band]).sum();
            bytes.push(to_byte((energy / samples.max(1.0)).sqrt()));
        }
    }
    Waveform::from_bytes(bytes).expect("four bytes were pushed for every point")
}

/// See [`Waveform`] for the scale.
fn to_byte(level: f32) -> u8 {
    (level.clamp(0.0, 1.0).sqrt() * 255.0).round() as u8
}
