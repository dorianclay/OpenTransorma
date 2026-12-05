//! The DSP slot: processing applied to the audio between the ring buffer and the
//! device, after resampling and before the volume fader.
//!
//! ```text
//! ring buffer ─▶ Song gain (normalization) ─▶ EQ ─▶ look-ahead limiter ─▶ volume fader
//! ```
//!
//! Stages run inside the device callback, so they never block, lock or allocate: all
//! memory is allocated when the chain is built (when an output opens). Settings reach
//! them through atomics ([`DspControls`]), and each Song's gain through a lock-free
//! queue of [`GainChange`]s tagged with the stream position where the Song starts, so a
//! gain can change exactly at a Song boundary (gapless, #32). Every change is smoothed,
//! so nothing clicks.

mod eq;
mod limiter;
mod normalize;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use eq::Equalizer;
pub use eq::{EQ_BAND_HZ, EQ_BANDS, EQ_MAX_DB, EqSettings};
#[cfg(test)]
pub(crate) use limiter::CEILING;
use limiter::Limiter;
pub(crate) use normalize::GainChange;
use normalize::SongGain;

use super::decode::Format;
use super::gain::{GainMode, Loudness, LoudnessBook, linear_gain, read_replay_gain};

/// How many Song-gain changes can wait for the device callback. One is queued per Song
/// started, so a handful is plenty.
const GAIN_QUEUE: usize = 32;

/// One processing stage.
pub(crate) trait Stage: Send {
    /// Processes interleaved samples in place.
    fn process(&mut self, samples: &mut [f32], channels: usize);
}

/// The user's DSP settings, shared by the engine and every output's callback.
#[derive(Debug)]
pub(crate) struct DspControls {
    normalize: AtomicBool,
    eq_gains: [AtomicU32; EQ_BANDS],
    /// Tests of the engine itself leave the limiter out, so what they hear isn't
    /// delayed by its look-ahead. Outputs opened afterwards are built without it.
    #[cfg(test)]
    pub without_limiter: AtomicBool,
}

impl Default for DspControls {
    /// Normalization on, EQ flat.
    fn default() -> Self {
        Self {
            normalize: AtomicBool::new(true),
            eq_gains: std::array::from_fn(|_| AtomicU32::new(0f32.to_bits())),
            #[cfg(test)]
            without_limiter: AtomicBool::new(false),
        }
    }
}

impl DspControls {
    pub fn set_normalization(&self, on: bool) {
        self.normalize.store(on, Ordering::Relaxed);
    }

    pub fn normalization(&self) -> bool {
        self.normalize.load(Ordering::Relaxed)
    }

    /// Sets the EQ; a disabled EQ is flat.
    pub fn set_eq(&self, eq: &EqSettings) {
        let gains = eq.effective_gains_db();
        for (slot, gain) in self.eq_gains.iter().zip(gains) {
            slot.store(gain.to_bits(), Ordering::Relaxed);
        }
    }

    fn eq_gain_db(&self, band: usize) -> f32 {
        f32::from_bits(self.eq_gains[band].load(Ordering::Relaxed))
    }
}

/// The engine's side of the DSP: the shared settings, and the loudness of the Songs
/// the Queue told it about. Never touched by the device callback.
#[derive(Debug, Default)]
pub(crate) struct Dsp {
    pub controls: Arc<DspControls>,
    book: Mutex<LoudnessBook>,
}

impl Dsp {
    pub fn set_loudness(&self, path: &Path, loudness: Loudness) {
        self.book.lock().unwrap().remember(path, loudness);
    }

    pub fn set_gain_mode(&self, mode: GainMode) {
        self.book.lock().unwrap().mode = mode;
    }

    /// The linear gain the Song at `path` plays at: from its ReplayGain tags when it
    /// has them, else from the loudness given with [`Dsp::set_loudness`], else a typical
    /// cut ([`super::gain::UNKNOWN_GAIN_DB`]).
    /// Reads the file's tags, so call it where file I/O is fine (the engine thread).
    pub fn song_gain(&self, path: &Path) -> f32 {
        let tagged = read_replay_gain(path);
        let book = self.book.lock().unwrap();
        let loudness = tagged.or_else(|| book.get(path)).unwrap_or_default();
        linear_gain(&loudness, book.mode)
    }
}

/// The stages, run in order.
#[derive(Default)]
pub(crate) struct DspChain {
    gain: Option<SongGain>,
    eq: Option<Equalizer>,
    limiter: Option<Limiter>,
    /// Extra stages after the built-in ones (tests).
    stages: Vec<Box<dyn Stage>>,
}

/// How many frames the limiter delays audio by at `format`.
#[cfg(test)]
pub(crate) fn limiter_latency_frames(format: Format) -> usize {
    Limiter::new(format).latency_frames()
}

impl DspChain {
    /// The full chain for an output of `format`. `song_gain` is the linear gain of the
    /// Song playing now; later Songs' gains are sent through the returned producer.
    pub fn new(
        format: Format,
        controls: Arc<DspControls>,
        song_gain: f32,
    ) -> (Self, rtrb::Producer<GainChange>) {
        let (producer, consumer) = rtrb::RingBuffer::new(GAIN_QUEUE);
        #[cfg(test)]
        let limiter = !controls.without_limiter.load(Ordering::Relaxed);
        #[cfg(not(test))]
        let limiter = true;
        let chain = Self {
            gain: Some(SongGain::new(
                consumer,
                Arc::clone(&controls),
                song_gain,
                format.rate,
            )),
            eq: Some(Equalizer::new(controls, format)),
            limiter: limiter.then(|| Limiter::new(format)),
            stages: Vec::new(),
        };
        (chain, producer)
    }

    #[cfg(test)]
    pub fn with(stages: Vec<Box<dyn Stage>>) -> Self {
        Self {
            stages,
            ..Self::default()
        }
    }

    /// Processes interleaved samples in place. `position` is the stream position (in
    /// samples written to the ring buffer) of `samples[0]`.
    pub fn process(&mut self, samples: &mut [f32], channels: usize, position: u64) {
        if let Some(gain) = &mut self.gain {
            gain.process(samples, channels, position);
        }
        if let Some(eq) = &mut self.eq {
            eq.process(samples, channels);
        }
        if let Some(limiter) = &mut self.limiter {
            limiter.process(samples, channels);
        }
        for stage in &mut self.stages {
            stage.process(samples, channels);
        }
    }

    /// How many frames the chain delays the audio by (the limiter's look-ahead).
    pub fn latency_frames(&self) -> usize {
        self.limiter.as_ref().map_or(0, Limiter::latency_frames)
    }

    /// Forgets the audio held in the stages (filter state, the limiter's look-ahead),
    /// after a seek or a new Song cut in. The next Song gain applies at once.
    pub fn reset(&mut self) {
        if let Some(gain) = &mut self.gain {
            gain.reset();
        }
        if let Some(eq) = &mut self.eq {
            eq.reset();
        }
        if let Some(limiter) = &mut self.limiter {
            limiter.reset();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    struct Gain(f32);

    impl Stage for Gain {
        fn process(&mut self, samples: &mut [f32], _channels: usize) {
            samples.iter_mut().for_each(|s| *s *= self.0);
        }
    }

    struct Invert;

    impl Stage for Invert {
        fn process(&mut self, samples: &mut [f32], _channels: usize) {
            samples.iter_mut().for_each(|s| *s = -*s);
        }
    }

    #[test]
    fn runs_its_stages_in_order() {
        let mut chain = DspChain::with(vec![Box::new(Gain(0.5)), Box::new(Invert)]);
        let mut samples = [1.0, -0.5];
        chain.process(&mut samples, 2, 0);
        assert_eq!(samples, [-0.5, 0.25]);
    }

    pub const RATE: u32 = 48_000;
    pub const STEREO: Format = Format {
        rate: RATE,
        channels: 2,
    };

    /// `seconds` of a stereo sine at `hz` and `amplitude`.
    pub fn sine(hz: f32, amplitude: f32, seconds: f32) -> Vec<f32> {
        let frames = (RATE as f32 * seconds) as usize;
        (0..frames)
            .flat_map(|i| {
                let v = amplitude * (i as f32 / RATE as f32 * hz * std::f32::consts::TAU).sin();
                [v, v]
            })
            .collect()
    }

    /// Runs `samples` through `chain` in device-sized blocks.
    pub fn run(chain: &mut DspChain, samples: &mut [f32], start: u64) {
        let mut position = start;
        for block in samples.chunks_mut(512 * 2) {
            chain.process(block, 2, position);
            position += block.len() as u64;
        }
    }

    pub fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    /// The largest change between consecutive samples of one channel.
    pub fn largest_step(samples: &[f32], channels: usize) -> f32 {
        let frames: Vec<&[f32]> = samples.chunks_exact(channels).collect();
        frames
            .windows(2)
            .flat_map(|w| w[0].iter().zip(w[1]).map(|(a, b)| (a - b).abs()))
            .fold(0.0, f32::max)
    }

    fn chain(song_gain: f32) -> (DspChain, rtrb::Producer<GainChange>, Arc<DspControls>) {
        let controls = Arc::new(DspControls::default());
        let (chain, gains) = DspChain::new(STEREO, Arc::clone(&controls), song_gain);
        (chain, gains, controls)
    }

    fn db(db: f32) -> f32 {
        10f32.powf(db / 20.0)
    }

    #[test]
    fn loud_and_quiet_masters_come_out_at_comparable_loudness() {
        // A "hot" master 20 dB louder than a quiet one, each with the gain its
        // measured loudness asks for.
        let loud = sine(1000.0, 0.9, 1.0);
        let quiet = sine(1000.0, 0.1, 1.0);
        let gain_for = |samples: &[f32]| {
            let lufs = crate::playback::measure::tests::lufs_of(samples, STEREO);
            crate::playback::Loudness::from_measurement(lufs, 0.0)
                .gain_db(crate::playback::GainMode::Track)
                .unwrap()
        };
        let (loud_gain, quiet_gain) = (gain_for(&loud), gain_for(&quiet));
        assert!(
            loud_gain < -10.0 && quiet_gain > 0.0,
            "{loud_gain} {quiet_gain}"
        );

        let mut out_loud = loud.clone();
        run(&mut chain(db(loud_gain)).0, &mut out_loud, 0);
        let mut out_quiet = quiet.clone();
        run(&mut chain(db(quiet_gain)).0, &mut out_quiet, 0);

        let settle = 2 * RATE as usize / 10;
        let ratio = rms(&out_loud[settle..]) / rms(&out_quiet[settle..]);
        let diff_db = 20.0 * ratio.log10();
        assert!(diff_db.abs() < 0.5, "loudness differs by {diff_db} dB");
    }

    #[test]
    fn positive_gain_on_a_hot_signal_never_exceeds_full_scale() {
        // A full-scale master with square-ish edges, boosted by 12 dB.
        let mut samples: Vec<f32> = sine(997.0, 1.0, 0.5)
            .iter()
            .map(|s| (s * 3.0).clamp(-1.0, 1.0))
            .collect();
        let (mut chain, _, _) = chain(db(12.0));
        run(&mut chain, &mut samples, 0);
        let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(peak <= CEILING, "peak {peak} above the ceiling");
        assert!(
            peak > CEILING * 0.9,
            "the limiter keeps the level up: {peak}"
        );
    }

    #[test]
    fn a_hot_eq_boost_is_limited_too() {
        let mut samples = sine(1000.0, 0.95, 0.5);
        let (mut chain, _, controls) = chain(1.0);
        let mut eq = EqSettings::default();
        eq.gains_db[5] = EQ_MAX_DB;
        controls.set_eq(&eq);
        run(&mut chain, &mut samples, 0);
        let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
        assert!(peak <= CEILING, "peak {peak}");
    }

    #[test]
    fn changing_settings_mid_song_does_not_click() {
        let mut samples = sine(440.0, 0.5, 2.0);
        let original_step = largest_step(&samples, 2);
        let (mut chain, mut gains, controls) = chain(db(-6.0));
        let block = 512 * 2;
        let mut position = 0u64;
        for (i, chunk) in samples.chunks_mut(block).enumerate() {
            match i {
                // Normalization off, then on again.
                20 => controls.set_normalization(false),
                40 => controls.set_normalization(true),
                // A big EQ change, then flat again.
                60 => {
                    let eq = EqSettings {
                        gains_db: [
                            12.0, -12.0, 12.0, -12.0, 12.0, -12.0, 12.0, -12.0, 12.0, -12.0,
                        ],
                        ..EqSettings::default()
                    };
                    controls.set_eq(&eq);
                }
                100 => controls.set_eq(&EqSettings::default()),
                // A new Song's gain arriving mid-block.
                130 => gains
                    .push(GainChange {
                        at: position + 300,
                        gain: db(4.0),
                    })
                    .unwrap(),
                _ => {}
            }
            chain.process(chunk, 2, position);
            position += chunk.len() as u64;
        }
        let step = largest_step(&samples, 2);
        // However the EQ shapes it, the output is a 440 Hz sine no louder than the
        // limiter's ceiling, which moves at most this much per sample. A click would.
        let smooth = CEILING * std::f32::consts::TAU * 440.0 / RATE as f32;
        assert!(
            step < smooth * 1.1,
            "largest step {step}, a smooth signal's is under {smooth} (dry: {original_step})"
        );
    }

    #[test]
    fn a_song_gain_applies_from_its_stream_position() {
        let (mut chain, mut gains, _) = chain(1.0);
        let mut samples = vec![0.25f32; 48_000 * 2];
        gains
            .push(GainChange {
                at: 24_000 * 2,
                gain: 0.5,
            })
            .unwrap();
        run(&mut chain, &mut samples, 0);
        let latency = Limiter::new(STEREO).latency_frames() * 2;
        // Before the change (allowing for the limiter's look-ahead): unchanged.
        assert!((samples[20_000 * 2] - 0.25).abs() < 1e-4);
        // Just before the change point plus latency: still unchanged.
        assert!((samples[24_000 * 2 + latency - 2] - 0.25).abs() < 1e-4);
        // Well after it: halved.
        assert!((samples[30_000 * 2] - 0.125).abs() < 1e-4);
    }

    #[test]
    fn normalization_off_plays_at_unity() {
        let (mut chain, _, controls) = chain(db(-10.0));
        controls.set_normalization(false);
        let mut samples = vec![0.25f32; 9600 * 2];
        run(&mut chain, &mut samples, 0);
        assert!(
            (samples[9000 * 2] - 0.25).abs() < 1e-4,
            "{}",
            samples[9000 * 2]
        );
    }

    #[test]
    fn reset_snaps_to_the_new_song_gain() {
        let (mut chain, mut gains, _) = chain(1.0);
        let mut first = vec![0.25f32; 4800 * 2];
        run(&mut chain, &mut first, 0);
        gains
            .push(GainChange {
                at: 20_000,
                gain: 0.5,
            })
            .unwrap();
        chain.reset();
        let mut second = vec![0.25f32; 4800 * 2];
        run(&mut chain, &mut second, 20_000);
        let latency = Limiter::new(STEREO).latency_frames() * 2;
        assert!(
            second[latency..].iter().all(|s| (s - 0.125).abs() < 1e-4),
            "the new Song starts at its own gain"
        );
    }
}
