//! The output side: the real-time render callback (ring buffer → DSP slot → volume) and
//! the backends that drive it. [`CpalBackend`] plays through the OS; tests use a fake
//! backend, so nothing here needs a sound card to be tested.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use super::decode::Format;
use super::dsp::DspChain;
use super::{OutputDevice, PlayerError};

/// How long a volume change or pause takes to fade, so it doesn't click.
const FADE_SECONDS: f32 = 0.01;

/// Settings the engine shares with every output it opens.
#[derive(Debug)]
pub(crate) struct Controls {
    paused: AtomicBool,
    volume: AtomicU32,
}

impl Controls {
    pub fn new(volume: f32) -> Self {
        Self {
            paused: AtomicBool::new(false),
            volume: AtomicU32::new(volume.to_bits()),
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn set_volume(&self, volume: f32) {
        self.volume.store(volume.to_bits(), Ordering::Relaxed);
    }

    fn target_gain(&self) -> f32 {
        if self.paused.load(Ordering::Relaxed) {
            0.0
        } else {
            f32::from_bits(self.volume.load(Ordering::Relaxed))
        }
    }
}

/// What went wrong with an output, as reported by its backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The device went away or the stream must be rebuilt.
    Lost,
    /// The OS moved a stream that follows the system default to a new default device.
    /// Playback continues.
    Rerouted,
}

/// State one open output shares between the engine and its render callback.
#[derive(Debug, Default)]
pub(crate) struct StreamState {
    /// Samples the callback has taken from the ring buffer, played or discarded.
    read: AtomicU64,
    /// Samples before this count are discarded unheard (a seek or a new Song).
    discard_until: AtomicU64,
    failure: Mutex<Option<Failure>>,
}

impl StreamState {
    pub fn read(&self) -> u64 {
        self.read.load(Ordering::Acquire)
    }

    /// Discards everything written to the ring buffer so far.
    pub fn discard_until(&self, written: u64) {
        self.discard_until.store(written, Ordering::Release);
    }

    pub fn fail(&self, failure: Failure) {
        let mut slot = self.failure.lock().unwrap();
        // Losing the device outranks being rerouted.
        if *slot != Some(Failure::Lost) {
            *slot = Some(failure);
        }
    }

    pub fn take_failure(&self) -> Option<Failure> {
        self.failure.lock().unwrap().take()
    }
}

/// The real-time half of an output: runs inside the device callback, so it never
/// blocks, locks or allocates.
pub(crate) struct Renderer {
    consumer: rtrb::Consumer<f32>,
    channels: usize,
    controls: Arc<Controls>,
    state: Arc<StreamState>,
    dsp: DspChain,
    read: u64,
    gain: f32,
    gain_step: f32,
}

impl Renderer {
    pub fn new(
        consumer: rtrb::Consumer<f32>,
        format: Format,
        controls: Arc<Controls>,
        state: Arc<StreamState>,
        dsp: DspChain,
    ) -> Self {
        Self {
            consumer,
            channels: format.channels,
            controls,
            state,
            dsp,
            read: 0,
            gain: 0.0,
            gain_step: 1.0 / (FADE_SECONDS * format.rate as f32),
        }
    }

    pub fn state(&self) -> Arc<StreamState> {
        Arc::clone(&self.state)
    }

    /// Fills `out` (interleaved, whole frames) with the next audio, or silence.
    pub fn render(&mut self, out: &mut [f32]) {
        let ch = self.channels;

        let discard = self.state.discard_until.load(Ordering::Acquire);
        if self.read < discard {
            let n = ((discard - self.read) as usize).min(self.consumer.slots());
            if let Ok(chunk) = self.consumer.read_chunk(n) {
                chunk.commit_all();
                self.read += n as u64;
            }
            // Fade the new audio in rather than cutting to it.
            self.gain = 0.0;
        }

        let target = self.controls.target_gain();
        // Keep reading while fading out to a pause; stop once silent.
        let silent = target == 0.0 && self.gain == 0.0;
        let frames = out.len() / ch;
        let available = if silent {
            0
        } else {
            self.consumer.slots() / ch
        };
        let n = frames.min(available) * ch;
        if let Ok(chunk) = self.consumer.read_chunk(n) {
            let (a, b) = chunk.as_slices();
            out[..a.len()].copy_from_slice(a);
            out[a.len()..n].copy_from_slice(b);
            chunk.commit_all();
            self.read += n as u64;
        }
        out[n..].fill(0.0);

        self.dsp.process(out, ch);

        for frame in out.chunks_exact_mut(ch) {
            if self.gain < target {
                self.gain = (self.gain + self.gain_step).min(target);
            } else if self.gain > target {
                self.gain = (self.gain - self.gain_step).max(target);
            }
            for sample in frame {
                *sample *= self.gain;
            }
        }

        self.state.read.store(self.read, Ordering::Release);
    }
}

/// Something that can list output devices and play a [`Renderer`] on one.
pub(crate) trait Backend: Send {
    fn devices(&self) -> Result<Vec<OutputDevice>, PlayerError>;

    /// Opens `device`, or the system default when `None` or when that device isn't
    /// there. `connect` is given the output's format and returns the renderer to run.
    fn open(
        &self,
        device: Option<&str>,
        connect: &mut dyn FnMut(Format) -> Renderer,
    ) -> Result<Box<dyn Stream>, PlayerError>;
}

/// An open output. Dropping it stops it.
pub(crate) trait Stream: Send {
    fn format(&self) -> Format;
    /// The device in use.
    fn device(&self) -> OutputDevice;
    /// Stops or restarts the hardware, for long pauses.
    fn set_running(&self, running: bool);
}

/// Plays through the OS's default audio host (CoreAudio, WASAPI, ALSA).
pub(crate) struct CpalBackend;

impl CpalBackend {
    fn describe(device: &cpal::Device, default_id: Option<&str>) -> Option<OutputDevice> {
        let id = device.id().ok()?.to_string();
        let name = device
            .description()
            .map(|d| d.name().to_owned())
            .unwrap_or_else(|_| id.clone());
        let is_default = default_id == Some(id.as_str());
        Some(OutputDevice {
            id,
            name,
            is_default,
        })
    }

    fn default_id(host: &cpal::Host) -> Option<String> {
        Some(host.default_output_device()?.id().ok()?.to_string())
    }
}

impl Backend for CpalBackend {
    fn devices(&self) -> Result<Vec<OutputDevice>, PlayerError> {
        let host = cpal::default_host();
        let default_id = Self::default_id(&host);
        let devices = host
            .output_devices()
            .map_err(|e| PlayerError::Output(e.to_string()))?;
        Ok(devices
            .filter_map(|d| Self::describe(&d, default_id.as_deref()))
            .collect())
    }

    fn open(
        &self,
        device: Option<&str>,
        connect: &mut dyn FnMut(Format) -> Renderer,
    ) -> Result<Box<dyn Stream>, PlayerError> {
        let host = cpal::default_host();
        let default_id = Self::default_id(&host);
        // A stream opened on the default device follows the system default where the OS
        // supports that (CoreAudio, PipeWire); elsewhere a change is reported as lost.
        let chosen = device
            .and_then(|id| id.parse::<cpal::DeviceId>().ok())
            .and_then(|id| host.device_by_id(&id));
        if device.is_some() && chosen.is_none() {
            log::warn!("output device {device:?} isn't available; using the system default");
        }
        let device = chosen
            .or_else(|| host.default_output_device())
            .ok_or(PlayerError::NoOutputDevice)?;
        let description = Self::describe(&device, default_id.as_deref()).unwrap_or(OutputDevice {
            id: String::new(),
            name: "Unknown device".into(),
            is_default: false,
        });

        let config = device
            .default_output_config()
            .map_err(|e| PlayerError::Output(e.to_string()))?;
        let format = Format {
            rate: config.sample_rate(),
            channels: usize::from(config.channels()),
        };
        let renderer = connect(format);
        let stream = match config.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, config.config(), renderer),
            SampleFormat::F64 => build::<f64>(&device, config.config(), renderer),
            SampleFormat::I16 => build::<i16>(&device, config.config(), renderer),
            SampleFormat::I24 => build::<cpal::I24>(&device, config.config(), renderer),
            SampleFormat::I32 => build::<i32>(&device, config.config(), renderer),
            SampleFormat::U16 => build::<u16>(&device, config.config(), renderer),
            SampleFormat::U8 => build::<u8>(&device, config.config(), renderer),
            SampleFormat::I8 => build::<i8>(&device, config.config(), renderer),
            other => Err(PlayerError::Output(format!(
                "unsupported sample format {other}"
            ))),
        }?;
        stream
            .play()
            .map_err(|e| PlayerError::Output(e.to_string()))?;
        Ok(Box::new(CpalStream {
            stream,
            format,
            device: description,
        }))
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut renderer: Renderer,
) -> Result<cpal::Stream, PlayerError>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels);
    let state = renderer.state();
    // Allocated once, up front; callbacks larger than this are rendered in pieces.
    let mut scratch = vec![0.0f32; 4096 * channels];
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                for piece in data.chunks_mut(scratch.len()) {
                    let buf = &mut scratch[..piece.len()];
                    renderer.render(buf);
                    for (out, &s) in piece.iter_mut().zip(buf.iter()) {
                        *out = T::from_sample(s.clamp(-1.0, 1.0));
                    }
                }
            },
            move |err| match err.kind() {
                cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated => {
                    log::warn!("audio output lost: {err}");
                    state.fail(Failure::Lost);
                }
                cpal::ErrorKind::DeviceChanged => state.fail(Failure::Rerouted),
                _ => log::warn!("audio output error: {err}"),
            },
            None,
        )
        .map_err(|e| match e.kind() {
            cpal::ErrorKind::DeviceNotAvailable => PlayerError::NoOutputDevice,
            _ => PlayerError::Output(e.to_string()),
        })
}

struct CpalStream {
    stream: cpal::Stream,
    format: Format,
    device: OutputDevice,
}

impl Stream for CpalStream {
    fn format(&self) -> Format {
        self.format
    }

    fn device(&self) -> OutputDevice {
        self.device.clone()
    }

    fn set_running(&self, running: bool) {
        let result = if running {
            self.stream.play()
        } else {
            self.stream.pause()
        };
        if let Err(e) = result {
            // Not fatal: a stream that can't pause just keeps playing silence.
            log::debug!(
                "couldn't {} the output: {e}",
                if running { "start" } else { "pause" }
            );
        }
    }
}

#[cfg(test)]
pub(crate) mod fake {
    //! An output backend driven by the test: it renders only when asked to.

    use super::*;

    struct Device {
        info: OutputDevice,
        format: Format,
    }

    #[derive(Default)]
    struct Inner {
        devices: Vec<Device>,
        renderer: Option<Renderer>,
        current: Option<String>,
        running: bool,
        opened: usize,
    }

    #[derive(Clone, Default)]
    pub struct FakeBackend(Arc<Mutex<Inner>>);

    impl FakeBackend {
        /// A backend whose first device is the system default.
        pub fn new(devices: &[(&str, Format)]) -> Self {
            let fake = Self::default();
            fake.0.lock().unwrap().devices = devices
                .iter()
                .enumerate()
                .map(|(i, (id, format))| Device {
                    info: OutputDevice {
                        id: (*id).into(),
                        name: format!("Device {id}"),
                        is_default: i == 0,
                    },
                    format: *format,
                })
                .collect();
            fake
        }

        /// Plays `frames` frames, like one device callback, returning what was rendered.
        pub fn pull(&self, frames: usize) -> Vec<f32> {
            let mut inner = self.0.lock().unwrap();
            let Some(format) = inner.current.as_deref().and_then(|id| {
                inner
                    .devices
                    .iter()
                    .find(|d| d.info.id == id)
                    .map(|d| d.format)
            }) else {
                return Vec::new();
            };
            let mut out = vec![0.0; frames * format.channels];
            if let Some(r) = inner.renderer.as_mut() {
                r.render(&mut out);
            }
            out
        }

        /// The id of the device being played on, if any.
        pub fn current(&self) -> Option<String> {
            self.0.lock().unwrap().current.clone()
        }

        pub fn running(&self) -> bool {
            self.0.lock().unwrap().running
        }

        pub fn opened(&self) -> usize {
            self.0.lock().unwrap().opened
        }

        /// Unplugs a device: it disappears, and a stream on it reports itself lost.
        pub fn unplug(&self, id: &str) {
            let mut inner = self.0.lock().unwrap();
            inner.devices.retain(|d| d.info.id != id);
            if let Some(d) = inner.devices.first_mut() {
                d.info.is_default = true;
            }
            if inner.current.as_deref() == Some(id)
                && let Some(r) = &inner.renderer
            {
                r.state().fail(Failure::Lost);
            }
        }
    }

    impl Backend for FakeBackend {
        fn devices(&self) -> Result<Vec<OutputDevice>, PlayerError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .devices
                .iter()
                .map(|d| d.info.clone())
                .collect())
        }

        fn open(
            &self,
            device: Option<&str>,
            connect: &mut dyn FnMut(Format) -> Renderer,
        ) -> Result<Box<dyn Stream>, PlayerError> {
            let mut inner = self.0.lock().unwrap();
            let chosen = device
                .and_then(|id| inner.devices.iter().find(|d| d.info.id == id))
                .or_else(|| inner.devices.iter().find(|d| d.info.is_default))
                .ok_or(PlayerError::NoOutputDevice)?;
            let (info, format) = (chosen.info.clone(), chosen.format);
            inner.renderer = Some(connect(format));
            inner.current = Some(info.id.clone());
            inner.running = true;
            inner.opened += 1;
            Ok(Box::new(FakeStream {
                backend: self.clone(),
                info,
                format,
            }))
        }
    }

    struct FakeStream {
        backend: FakeBackend,
        info: OutputDevice,
        format: Format,
    }

    impl Stream for FakeStream {
        fn format(&self) -> Format {
            self.format
        }

        fn device(&self) -> OutputDevice {
            self.info.clone()
        }

        fn set_running(&self, running: bool) {
            self.backend.0.lock().unwrap().running = running;
        }
    }

    impl Drop for FakeStream {
        fn drop(&mut self) {
            let mut inner = self.backend.0.lock().unwrap();
            if inner.current.as_deref() == Some(self.info.id.as_str()) {
                inner.renderer = None;
                inner.current = None;
                inner.running = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn renderer(volume: f32) -> (rtrb::Producer<f32>, Renderer, Arc<Controls>) {
        let (producer, consumer) = rtrb::RingBuffer::new(1024);
        let controls = Arc::new(Controls::new(volume));
        let format = Format {
            rate: 1000,
            channels: 2,
        };
        let r = Renderer::new(
            consumer,
            format,
            Arc::clone(&controls),
            Arc::default(),
            DspChain::default(),
        );
        (producer, r, controls)
    }

    fn push(p: &mut rtrb::Producer<f32>, n: usize) {
        for _ in 0..n {
            p.push(1.0).unwrap();
        }
    }

    #[test]
    fn fades_in_to_the_volume_without_a_click() {
        let (mut p, mut r, _) = renderer(0.5);
        push(&mut p, 100);
        let mut out = vec![0.0; 100];
        r.render(&mut out);
        // 10 ms at 1 kHz: ten frames from silence to the volume.
        assert_eq!(out[0], 0.1);
        assert!((out[18] - 0.5).abs() < 1e-6);
        assert!(out[20..].iter().all(|&s| (s - 0.5).abs() < 1e-6));
        assert_eq!(r.state().read(), 100);
    }

    #[test]
    fn runs_the_dsp_slot_before_the_volume_fader() {
        struct Halve;
        impl crate::playback::dsp::Stage for Halve {
            fn process(&mut self, samples: &mut [f32], _channels: usize) {
                samples.iter_mut().for_each(|s| *s *= 0.5);
            }
        }
        let (mut p, consumer) = rtrb::RingBuffer::new(64);
        let mut r = Renderer::new(
            consumer,
            Format {
                rate: 1000,
                channels: 2,
            },
            Arc::new(Controls::new(0.5)),
            Arc::default(),
            DspChain::with(vec![Box::new(Halve)]),
        );
        push(&mut p, 60);
        let mut out = vec![0.0; 60];
        r.render(&mut out);
        assert!((out[58] - 0.25).abs() < 1e-6, "{}", out[58]);
    }

    #[test]
    fn an_underrun_plays_silence_in_whole_frames() {
        let (mut p, mut r, _) = renderer(1.0);
        push(&mut p, 5);
        let mut out = vec![9.0; 8];
        r.render(&mut out);
        assert_eq!(r.state().read(), 4, "only whole frames are taken");
        assert_eq!(out[4..], [0.0; 4]);
    }

    #[test]
    fn pausing_fades_out_then_stops_reading() {
        let (mut p, mut r, controls) = renderer(1.0);
        push(&mut p, 1000);
        let mut out = vec![0.0; 40];
        r.render(&mut out);
        controls.set_paused(true);
        r.render(&mut out);
        assert!(out[38..].iter().all(|&s| s == 0.0), "faded out");
        let read = r.state().read();
        r.render(&mut out);
        assert_eq!(r.state().read(), read, "paused output reads nothing");
        assert!(out.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn discards_audio_written_before_a_seek() {
        let (mut p, mut r, _) = renderer(1.0);
        push(&mut p, 10);
        r.state().discard_until(10);
        for _ in 0..4 {
            p.push(0.25).unwrap();
        }
        let mut out = vec![0.0; 4];
        r.render(&mut out);
        assert_eq!(r.state().read(), 14);
        assert!(
            out.iter().all(|&s| s <= 0.25),
            "only post-seek audio plays: {out:?}"
        );
    }
}
