//! The Song-gain stage: applies each Song's normalization gain (ReplayGain or the
//! stored EBU R128 measurement), switching at the exact stream position where the Song
//! starts, with a short ramp so the change never clicks.

use std::sync::Arc;

use super::DspControls;

/// How long a gain change takes (time constant of the smoothing), in seconds.
const SMOOTHING_SECONDS: f32 = 0.005;

/// "From stream position `at` on, the Song gain is `gain`."
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct GainChange {
    /// Samples written to the ring buffer before the Song's first sample.
    pub at: u64,
    /// Linear gain.
    pub gain: f32,
}

pub(super) struct SongGain {
    changes: rtrb::Consumer<GainChange>,
    /// The next change, taken from the queue but not yet reached.
    next: Option<GainChange>,
    controls: Arc<DspControls>,
    /// The current Song's gain.
    song: f32,
    /// The gain applied now, moving towards the target.
    gain: f32,
    coefficient: f32,
    /// Jump straight to the target at the next sample (after a reset).
    snap: bool,
}

impl SongGain {
    pub fn new(
        changes: rtrb::Consumer<GainChange>,
        controls: Arc<DspControls>,
        song: f32,
        rate: u32,
    ) -> Self {
        let target = if controls.normalization() { song } else { 1.0 };
        Self {
            changes,
            next: None,
            controls,
            song,
            gain: target,
            coefficient: 1.0 - (-1.0 / (SMOOTHING_SECONDS * rate as f32)).exp(),
            snap: false,
        }
    }

    pub fn reset(&mut self) {
        self.snap = true;
    }

    pub fn process(&mut self, samples: &mut [f32], channels: usize, position: u64) {
        let normalize = self.controls.normalization();
        let mut position = position;
        for frame in samples.chunks_exact_mut(channels) {
            if self.next.is_none() {
                self.next = self.changes.pop().ok();
            }
            while let Some(change) = self.next.filter(|c| c.at <= position) {
                self.song = change.gain;
                self.next = self.changes.pop().ok();
            }
            let target = if normalize { self.song } else { 1.0 };
            if self.snap {
                self.gain = target;
                self.snap = false;
            } else if self.gain != target {
                self.gain += (target - self.gain) * self.coefficient;
                if (target - self.gain).abs() < 1e-6 {
                    self.gain = target;
                }
            }
            for sample in frame {
                *sample *= self.gain;
            }
            position += channels as u64;
        }
    }
}
