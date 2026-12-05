//! The DSP slot: processing applied to the audio between the ring buffer and the
//! device, after resampling and before the volume fader.
//!
//! Empty for now. Normalization (ReplayGain / EBU R128 gain), EQ and the look-ahead
//! limiter go here (#33), in that order. Stages run inside the device callback, so they
//! must not block, lock or allocate; settings reach them through atomics or a lock-free
//! queue. A gain that must change exactly at a Song boundary (gapless, #32) needs the
//! boundary's position in the stream, which [`super::output::StreamState`] can count.

/// One processing stage.
pub(crate) trait Stage: Send {
    /// Processes interleaved samples in place.
    fn process(&mut self, samples: &mut [f32], channels: usize);
}

/// The stages, run in order.
#[derive(Default)]
pub(crate) struct DspChain {
    stages: Vec<Box<dyn Stage>>,
}

impl DspChain {
    #[cfg(test)]
    pub fn with(stages: Vec<Box<dyn Stage>>) -> Self {
        Self { stages }
    }

    pub fn process(&mut self, samples: &mut [f32], channels: usize) {
        for stage in &mut self.stages {
            stage.process(samples, channels);
        }
    }
}

#[cfg(test)]
mod tests {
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
        chain.process(&mut samples, 2);
        assert_eq!(samples, [-0.5, 0.25]);
    }
}
