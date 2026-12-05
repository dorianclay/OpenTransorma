//! The EQ: a ten-band graphic equalizer made of peaking biquad filters (RBJ cookbook),
//! one per octave. Settings are per device (`device.json`); presets come later.
//!
//! Band gains glide towards their settings a fraction of a dB at a time, with the
//! filter coefficients recomputed every few frames, so moving a slider never clicks.
//! Bands at 0 dB are skipped, so a flat EQ leaves the audio untouched.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::super::decode::Format;
use super::DspControls;

/// The number of EQ bands.
pub const EQ_BANDS: usize = 10;
/// The bands' centre frequencies, in Hz (ISO octave bands).
pub const EQ_BAND_HZ: [f32; EQ_BANDS] = [
    31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];
/// The most a band can boost or cut, in dB.
pub const EQ_MAX_DB: f32 = 12.0;
/// One octave wide.
const Q: f32 = std::f32::consts::SQRT_2;
/// Frames between coefficient updates while a band is moving.
const BLOCK: usize = 32;
/// How far a band's gain moves per block, in dB (about 375 dB/s at 48 kHz).
const STEP_DB: f32 = 0.25;
/// How long a band keeps filtering after reaching 0 dB, so its ringing dies away
/// before it is switched out.
const SETTLE_SECONDS: f32 = 0.25;

/// The EQ settings for this device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EqSettings {
    pub enabled: bool,
    /// Each band's gain in dB, in [`EQ_BAND_HZ`] order, within ±[`EQ_MAX_DB`].
    pub gains_db: [f32; EQ_BANDS],
}

impl Default for EqSettings {
    /// On, and flat.
    fn default() -> Self {
        Self {
            enabled: true,
            gains_db: [0.0; EQ_BANDS],
        }
    }
}

impl EqSettings {
    /// The gains to apply: all zero when disabled, clamped to ±[`EQ_MAX_DB`].
    pub(crate) fn effective_gains_db(&self) -> [f32; EQ_BANDS] {
        if !self.enabled {
            return [0.0; EQ_BANDS];
        }
        self.gains_db.map(|g| {
            if g.is_finite() {
                g.clamp(-EQ_MAX_DB, EQ_MAX_DB)
            } else {
                0.0
            }
        })
    }
}

#[derive(Clone, Copy, Default)]
struct Coefficients {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Coefficients {
    fn peaking(hz: f32, gain_db: f32, rate: f32) -> Self {
        let hz = hz.min(rate * 0.45);
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = std::f32::consts::TAU * hz / rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * Q);
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: -2.0 * cos / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }
}

/// Direct form I history, which tolerates coefficient changes well.
#[derive(Clone, Copy, Default)]
struct History {
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

struct Band {
    hz: f32,
    gain_db: f32,
    coefficients: Coefficients,
    /// Blocks since the band reached 0 dB; it is skipped once its filter has settled.
    flat_blocks: usize,
    /// One per channel.
    history: Vec<History>,
}

pub(super) struct Equalizer {
    controls: Arc<DspControls>,
    rate: f32,
    channels: usize,
    /// Blocks a band stays at 0 dB before it is skipped.
    settle_blocks: usize,
    bands: Vec<Band>,
}

impl Equalizer {
    pub fn new(controls: Arc<DspControls>, format: Format) -> Self {
        let channels = format.channels.max(1);
        let rate = format.rate.max(1) as f32;
        let bands = EQ_BAND_HZ
            .iter()
            .map(|&hz| Band {
                hz,
                gain_db: 0.0,
                coefficients: Coefficients::peaking(hz, 0.0, rate),
                flat_blocks: usize::MAX,
                history: vec![History::default(); channels],
            })
            .collect();
        let mut eq = Self {
            controls,
            rate,
            channels,
            settle_blocks: (SETTLE_SECONDS * rate) as usize / BLOCK + 1,
            bands,
        };
        // Start at the current settings rather than gliding to them.
        for i in 0..EQ_BANDS {
            let target = eq.controls.eq_gain_db(i);
            let band = &mut eq.bands[i];
            band.gain_db = target;
            band.coefficients = Coefficients::peaking(band.hz, target, rate);
        }
        eq
    }

    pub fn reset(&mut self) {
        for band in &mut self.bands {
            band.history.fill(History::default());
        }
    }

    pub fn process(&mut self, samples: &mut [f32], channels: usize) {
        if channels != self.channels {
            return;
        }
        for block in samples.chunks_mut(BLOCK * channels) {
            for (i, band) in self.bands.iter_mut().enumerate() {
                let target = self.controls.eq_gain_db(i);
                if band.gain_db != target {
                    let step = (target - band.gain_db).clamp(-STEP_DB, STEP_DB);
                    band.gain_db += step;
                    if (target - band.gain_db).abs() < 1e-4 {
                        band.gain_db = target;
                    }
                    band.coefficients = Coefficients::peaking(band.hz, band.gain_db, self.rate);
                }
                if band.gain_db == 0.0 {
                    band.flat_blocks = band.flat_blocks.saturating_add(1);
                } else {
                    band.flat_blocks = 0;
                }
                if band.flat_blocks > self.settle_blocks {
                    // Flat and settled: the filter is the identity. Zeroed history is
                    // consistent with that, so the band can come back without a click.
                    band.history.fill(History::default());
                    continue;
                }
                let c = band.coefficients;
                for frame in block.chunks_exact_mut(channels) {
                    for (x, h) in frame.iter_mut().zip(&mut band.history) {
                        let y = c.b0 * *x + c.b1 * h.x1 + c.b2 * h.x2 - c.a1 * h.y1 - c.a2 * h.y2;
                        *h = History {
                            x1: *x,
                            x2: h.x1,
                            y1: y,
                            y2: h.y1,
                        };
                        *x = y;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::dsp::tests::{RATE, STEREO, rms, sine};

    fn eq_with(gains: [f32; EQ_BANDS]) -> Equalizer {
        let controls = Arc::new(DspControls::default());
        controls.set_eq(&EqSettings {
            enabled: true,
            gains_db: gains,
        });
        Equalizer::new(controls, STEREO)
    }

    fn gain_at(eq: &mut Equalizer, hz: f32) -> f32 {
        let input = sine(hz, 0.25, 0.5);
        let mut out = input.clone();
        eq.process(&mut out, 2);
        let settle = RATE as usize / 10 * 2;
        20.0 * (rms(&out[settle..]) / rms(&input[settle..])).log10()
    }

    #[test]
    fn flat_is_bit_exact() {
        let mut eq = eq_with([0.0; EQ_BANDS]);
        let input = sine(1000.0, 0.5, 0.1);
        let mut out = input.clone();
        eq.process(&mut out, 2);
        assert_eq!(out, input);
    }

    #[test]
    fn boosts_and_cuts_the_chosen_band() {
        let mut gains = [0.0; EQ_BANDS];
        gains[5] = 6.0; // 1 kHz
        gains[8] = -6.0; // 8 kHz
        let mut eq = eq_with(gains);
        assert!((gain_at(&mut eq, 1000.0) - 6.0).abs() < 0.5);
        eq.reset();
        assert!((gain_at(&mut eq, 8000.0) + 6.0).abs() < 0.5);
        eq.reset();
        assert!(
            gain_at(&mut eq, 125.0).abs() < 1.0,
            "other bands barely move"
        );
    }

    #[test]
    fn disabled_is_flat_and_gains_are_clamped() {
        let mut settings = EqSettings {
            enabled: false,
            gains_db: [6.0; EQ_BANDS],
        };
        assert_eq!(settings.effective_gains_db(), [0.0; EQ_BANDS]);
        settings.enabled = true;
        settings.gains_db[0] = 40.0;
        settings.gains_db[1] = f32::NAN;
        let gains = settings.effective_gains_db();
        assert_eq!(gains[0], EQ_MAX_DB);
        assert_eq!(gains[1], 0.0);
    }

    #[test]
    fn settings_default_to_on_and_flat_and_round_trip() {
        let settings: EqSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings, EqSettings::default());
        assert!(settings.enabled);
        let mut changed = settings.clone();
        changed.gains_db[2] = -3.5;
        let json = serde_json::to_string(&changed).unwrap();
        assert_eq!(serde_json::from_str::<EqSettings>(&json).unwrap(), changed);
    }
}
