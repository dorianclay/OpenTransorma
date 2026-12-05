//! A look-ahead peak limiter, last in the chain, so a positive gain (normalization or
//! EQ) never clips.
//!
//! The audio is delayed by a few milliseconds. Meanwhile the limiter works out the gain
//! each frame needs to stay under [`CEILING`], takes the minimum over the look-ahead
//! window, lets it recover slowly (release) and smooths it with a moving average as long
//! as the window. Because every value averaged covers the frame leaving the delay, the
//! gain has fully come down by the time a peak plays: no overshoot, and no instant gain
//! jump that would distort. Stereo channels share one gain, so the image doesn't shift.
//!
//! It is "true-peak-ish": besides the samples it also checks a cubic estimate of the
//! peak halfway between them, and the ceiling sits 1 dB under full scale (the EBU R128
//! true-peak limit), which leaves room for what the estimate misses.

use super::super::decode::Format;

/// The highest level the limiter lets through: -1 dBFS.
pub(crate) const CEILING: f32 = 0.891_250_9;
/// How far ahead the limiter looks, which is also how long gain reductions take.
const LOOKAHEAD_SECONDS: f32 = 0.003;
/// How quickly the gain recovers after a peak (time constant).
const RELEASE_SECONDS: f32 = 0.1;

pub(super) struct Limiter {
    channels: usize,
    /// Frames of look-ahead (the moving average's length).
    lookahead: usize,
    /// Per channel, the last `lookahead + 1` input samples, as a ring.
    delay: Vec<f32>,
    delay_len: usize,
    /// Per channel, the three previous input samples, newest first.
    history: Vec<[f32; 3]>,
    /// Sliding minimum of the needed gain over `lookahead + 2` frames: a monotonic
    /// queue of (frame, gain), as a ring.
    queue: Vec<(u64, f32)>,
    queue_head: usize,
    queue_len: usize,
    window: u64,
    /// The held gain after release smoothing.
    released: f32,
    release: f32,
    /// The last `lookahead` released gains, as a ring, and their sum.
    average: Vec<f32>,
    sum: f64,
    frame: u64,
}

impl Limiter {
    pub fn new(format: Format) -> Self {
        let channels = format.channels.max(1);
        let rate = format.rate.max(1) as f32;
        let lookahead = ((LOOKAHEAD_SECONDS * rate).ceil() as usize).max(1);
        let delay_len = lookahead + 1;
        let window = lookahead as u64 + 2;
        let mut limiter = Self {
            channels,
            lookahead,
            delay: vec![0.0; delay_len * channels],
            delay_len,
            history: vec![[0.0; 3]; channels],
            queue: vec![(0, 1.0); window as usize + 1],
            queue_head: 0,
            queue_len: 0,
            window,
            released: 1.0,
            release: 1.0 - (-1.0 / (RELEASE_SECONDS * rate)).exp(),
            average: vec![1.0; lookahead],
            sum: lookahead as f64,
            frame: 0,
        };
        limiter.reset();
        limiter
    }

    /// How many frames late the limiter's output is.
    pub fn latency_frames(&self) -> usize {
        self.delay_len
    }

    pub fn reset(&mut self) {
        self.delay.fill(0.0);
        self.history.fill([0.0; 3]);
        self.queue_head = 0;
        self.queue_len = 0;
        self.released = 1.0;
        self.average.fill(1.0);
        self.sum = self.lookahead as f64;
    }

    pub fn process(&mut self, samples: &mut [f32], channels: usize) {
        if channels != self.channels {
            return;
        }
        for frame in samples.chunks_exact_mut(channels) {
            let k = self.frame;
            self.frame += 1;

            // The peak this frame brings: the samples, and the estimate between the
            // previous two samples (which needs this one).
            let mut peak = 0f32;
            for (x, h) in frame.iter().zip(&mut self.history) {
                let mid = (-h[2] + 9.0 * h[1] + 9.0 * h[0] - x) / 16.0;
                peak = peak.max(x.abs()).max(mid.abs());
                *h = [*x, h[0], h[1]];
            }
            let needed = if peak > CEILING { CEILING / peak } else { 1.0 };

            // Sliding minimum over the window.
            let cap = self.queue.len();
            while self.queue_len > 0 {
                let back = (self.queue_head + self.queue_len - 1) % cap;
                if self.queue[back].1 >= needed {
                    self.queue_len -= 1;
                } else {
                    break;
                }
            }
            let slot = (self.queue_head + self.queue_len) % cap;
            self.queue[slot] = (k, needed);
            self.queue_len += 1;
            while self.queue[self.queue_head].0 + self.window <= k {
                self.queue_head = (self.queue_head + 1) % cap;
                self.queue_len -= 1;
            }
            let held = self.queue[self.queue_head].1;

            // Drop at once, recover slowly.
            self.released = if held < self.released {
                held
            } else {
                self.released + (held - self.released) * self.release
            };

            // Moving average over the look-ahead.
            let i = (k % self.lookahead as u64) as usize;
            self.sum += f64::from(self.released) - f64::from(self.average[i]);
            self.average[i] = self.released;
            let gain = ((self.sum / self.lookahead as f64) as f32).min(1.0);

            let d = (k % self.delay_len as u64) as usize * channels;
            for (c, sample) in frame.iter_mut().enumerate() {
                let delayed = std::mem::replace(&mut self.delay[d + c], *sample);
                *sample = (delayed * gain).clamp(-CEILING, CEILING);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::dsp::tests::{STEREO, largest_step, sine};

    #[test]
    fn quiet_audio_passes_unchanged_but_late() {
        let mut limiter = Limiter::new(STEREO);
        let input = sine(440.0, 0.5, 0.1);
        let mut out = input.clone();
        limiter.process(&mut out, 2);
        let latency = limiter.latency_frames() * 2;
        assert_eq!(out[..latency], vec![0.0; latency][..]);
        for (o, i) in out[latency..].iter().zip(&input) {
            assert!((o - i).abs() < 1e-6);
        }
    }

    #[test]
    fn a_sudden_peak_is_caught_without_a_jump() {
        let mut limiter = Limiter::new(STEREO);
        // Silence-ish, then a burst 4x over the ceiling.
        let mut samples = sine(200.0, 0.1, 0.05);
        samples.extend(sine(200.0, 3.6, 0.2));
        let mut out = samples.clone();
        limiter.process(&mut out, 2);
        let peak = out.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(peak <= CEILING, "{peak}");
        // The gain ramps down over the look-ahead instead of cutting: nothing here
        // moves faster than the loud input itself does once limited.
        assert!(largest_step(&out, 2) < 0.1, "{}", largest_step(&out, 2));
    }

    #[test]
    fn recovers_after_a_peak() {
        let mut limiter = Limiter::new(STEREO);
        let mut samples = sine(200.0, 2.0, 0.1);
        samples.extend(sine(200.0, 0.5, 1.0));
        limiter.process(&mut samples, 2);
        let tail = &samples[samples.len() - 4800..];
        let peak = tail.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!((peak - 0.5).abs() < 0.01, "back to unity gain: {peak}");
    }
}
