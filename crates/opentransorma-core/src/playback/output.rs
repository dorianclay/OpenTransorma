//! The output side: the real-time render callback (ring buffer → DSP slot → volume) and
//! the backends that drive it. [`CpalBackend`] plays through the OS; tests use a fake
//! backend, so nothing here needs a sound card to be tested.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use super::decode::Format;
use super::dsp::DspChain;
use super::{OutputDevice, PlayerError};

/// How long a volume change or pause takes to fade, so it doesn't click.
const FADE_SECONDS: f32 = 0.01;
/// How long opening an output device may take before the engine gives up on it. Some
/// devices never finish opening (seen with the BlackHole 2ch virtual device on macOS),
/// and the player must not freeze with them. Bluetooth devices can take a second or two.
pub(crate) const OPEN_TIMEOUT: Duration = Duration::from_secs(5);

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
    /// Samples the callback has taken from the ring buffer and sent to the device (or
    /// discarded). Audio still inside the DSP chain's look-ahead doesn't count yet, so
    /// this is what has been heard.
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
    /// Which of the last frames sent into the DSP chain were audio (not silence), for
    /// as many frames as the chain delays: those are still inside it, not yet heard.
    in_chain: Box<[bool]>,
    in_chain_pos: usize,
    audio_in_chain: usize,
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
            in_chain: vec![false; dsp.latency_frames()].into_boxed_slice(),
            dsp,
            read: 0,
            in_chain_pos: 0,
            audio_in_chain: 0,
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
            self.dsp.reset();
            self.in_chain.fill(false);
            self.audio_in_chain = 0;
        }
        let position = self.read;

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

        self.dsp.process(out, ch, position);
        if !self.in_chain.is_empty() {
            for i in 0..frames {
                let audio = i < n / ch;
                let slot = &mut self.in_chain[self.in_chain_pos];
                self.audio_in_chain = self.audio_in_chain + usize::from(audio) - usize::from(*slot);
                *slot = audio;
                self.in_chain_pos = (self.in_chain_pos + 1) % self.in_chain.len();
            }
        }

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

        let heard = self.read - (self.audio_in_chain * ch) as u64;
        self.state.read.store(heard, Ordering::Release);
    }
}

/// Something that can list output devices and play a [`Renderer`] on one.
pub(crate) trait Backend: Send + Sync {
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

/// Opens outputs off the engine thread, so a device that never finishes opening can't
/// freeze the player: [`Opener::open`] starts the open and the engine waits for it a
/// little at a time, keeping the current output fed, until the timeout runs out.
pub(crate) struct Opener {
    backend: Arc<dyn Backend>,
    timeout: Duration,
}

impl Opener {
    pub fn new(backend: Box<dyn Backend>, timeout: Duration) -> Self {
        Self {
            backend: Arc::from(backend),
            timeout,
        }
    }

    pub fn devices(&self) -> Result<Vec<OutputDevice>, PlayerError> {
        self.backend.devices()
    }

    /// Starts opening `device` (see [`Backend::open`]) on a thread of its own. `connect`
    /// returns the renderer to run and something for the engine, such as the other end
    /// of the renderer's ring buffer, handed back with the stream.
    pub fn open<T: Send + 'static>(
        &self,
        device: Option<&str>,
        mut connect: impl FnMut(Format) -> (Renderer, T) + Send + 'static,
    ) -> PendingOpen<T> {
        let label = device.map_or_else(
            || "the system default output device".to_owned(),
            |id| format!("output device {id}"),
        );
        let handoff = Arc::new(Handoff {
            slot: Mutex::new(Slot::Opening),
            done: Condvar::new(),
        });
        let backend = Arc::clone(&self.backend);
        let device = device.map(str::to_owned);
        let worker = Arc::clone(&handoff);
        let spawned = thread::Builder::new()
            .name("output-open".into())
            .spawn(move || {
                let mut extra = None;
                let result = backend
                    .open(device.as_deref(), &mut |format| {
                        let (renderer, t) = connect(format);
                        extra = Some(t);
                        renderer
                    })
                    .map(|stream| (stream, extra.expect("the backend connects a renderer")));
                worker.finish(result);
            });
        if let Err(e) = spawned {
            handoff.finish(Err(PlayerError::Output(format!(
                "couldn't start opening the output: {e}"
            ))));
        }
        PendingOpen {
            handoff,
            deadline: Instant::now() + self.timeout,
            label,
        }
    }
}

type Opened<T> = Result<(Box<dyn Stream>, T), PlayerError>;

/// Where an open's thread leaves its result for the engine.
struct Handoff<T> {
    slot: Mutex<Slot<T>>,
    done: Condvar,
}

enum Slot<T> {
    Opening,
    Done(Opened<T>),
    /// The engine took the result, or stopped waiting for it.
    Closed,
}

impl<T> Handoff<T> {
    fn finish(&self, result: Opened<T>) {
        let mut slot = self.slot.lock().unwrap();
        if matches!(*slot, Slot::Opening) {
            *slot = Slot::Done(result);
            self.done.notify_all();
        } else {
            drop(slot);
            // Nobody is waiting any more: a stream that opened too late is closed here,
            // on the open's own thread, so it never plays and never replaces the output.
            if let Ok((stream, _)) = result {
                log::warn!(
                    "output device {} opened after the engine gave up on it; closing it",
                    stream.device().name
                );
            }
        }
    }
}

/// An output being opened. Dropping it gives up on the open.
pub(crate) struct PendingOpen<T> {
    handoff: Arc<Handoff<T>>,
    deadline: Instant,
    label: String,
}

impl<T> PendingOpen<T> {
    /// Waits up to `step` for the open to finish. `None` means it's still going and the
    /// timeout hasn't run out; once it has, this gives up and returns the error.
    pub fn wait(&self, step: Duration) -> Option<Opened<T>> {
        let slot = self.handoff.slot.lock().unwrap();
        let now = Instant::now();
        let step = step.min(self.deadline.saturating_duration_since(now));
        let (mut slot, _) = self
            .handoff
            .done
            .wait_timeout_while(slot, step, |s| matches!(s, Slot::Opening))
            .unwrap();
        match std::mem::replace(&mut *slot, Slot::Closed) {
            Slot::Done(result) => Some(result),
            Slot::Opening if Instant::now() < self.deadline => {
                *slot = Slot::Opening;
                None
            }
            // The open's thread may be stuck for good; it's left to finish on its own.
            Slot::Opening | Slot::Closed => {
                Some(Err(PlayerError::OutputTimeout(self.label.clone())))
            }
        }
    }
}

impl<T> Drop for PendingOpen<T> {
    fn drop(&mut self) {
        // Whatever arrives later is closed by the open's thread.
        *self.handoff.slot.lock().unwrap() = Slot::Closed;
    }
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
    //! An output backend driven by the test: it renders only when asked to. Like a real
    //! one, it can have several streams open at once, on different devices.

    use super::*;

    struct Device {
        info: OutputDevice,
        format: Format,
        /// Opening this device waits here until the test releases it.
        stall: Option<Arc<Gate>>,
    }

    /// An open stream.
    struct Live {
        serial: usize,
        id: String,
        format: Format,
        renderer: Renderer,
        running: bool,
    }

    #[derive(Default)]
    struct Inner {
        devices: Vec<Device>,
        /// Oldest first.
        live: Vec<Live>,
        opened: usize,
    }

    /// Holds back an open until released, standing in for a device that hangs.
    #[derive(Default)]
    pub struct Gate {
        released: Mutex<bool>,
        changed: Condvar,
    }

    impl Gate {
        pub fn release(&self) {
            *self.released.lock().unwrap() = true;
            self.changed.notify_all();
        }

        fn wait(&self) {
            let released = self.released.lock().unwrap();
            drop(self.changed.wait_while(released, |r| !*r).unwrap());
        }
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
                    stall: None,
                })
                .collect();
            fake
        }

        /// Makes opening `id` hang until the returned gate is released (if ever).
        pub fn stall(&self, id: &str) -> Arc<Gate> {
            let gate = Arc::new(Gate::default());
            let mut inner = self.0.lock().unwrap();
            let device = inner.devices.iter_mut().find(|d| d.info.id == id);
            device.expect("no such device").stall = Some(Arc::clone(&gate));
            gate
        }

        /// Plays `frames` frames on the newest stream, like one device callback,
        /// returning what was rendered.
        pub fn pull(&self, frames: usize) -> Vec<f32> {
            let mut inner = self.0.lock().unwrap();
            let Some(live) = inner.live.last_mut() else {
                return Vec::new();
            };
            let mut out = vec![0.0; frames * live.format.channels];
            live.renderer.render(&mut out);
            out
        }

        /// The id of the device being played on (the newest stream), if any.
        pub fn current(&self) -> Option<String> {
            self.0.lock().unwrap().live.last().map(|l| l.id.clone())
        }

        /// The devices of every open stream, oldest first.
        pub fn live(&self) -> Vec<String> {
            let inner = self.0.lock().unwrap();
            inner.live.iter().map(|l| l.id.clone()).collect()
        }

        pub fn running(&self) -> bool {
            self.0
                .lock()
                .unwrap()
                .live
                .last()
                .is_some_and(|l| l.running)
        }

        /// How many streams have been opened, including ones closed since.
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
            for live in inner.live.iter().filter(|l| l.id == id) {
                live.renderer.state().fail(Failure::Lost);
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
            let (info, format, stall) = {
                let inner = self.0.lock().unwrap();
                let chosen = device
                    .and_then(|id| inner.devices.iter().find(|d| d.info.id == id))
                    .or_else(|| inner.devices.iter().find(|d| d.info.is_default))
                    .ok_or(PlayerError::NoOutputDevice)?;
                (chosen.info.clone(), chosen.format, chosen.stall.clone())
            };
            // Hang without holding the lock, so listing devices still works meanwhile.
            if let Some(gate) = stall {
                gate.wait();
            }
            let renderer = connect(format);
            let mut inner = self.0.lock().unwrap();
            inner.opened += 1;
            let serial = inner.opened;
            inner.live.push(Live {
                serial,
                id: info.id.clone(),
                format,
                renderer,
                running: true,
            });
            Ok(Box::new(FakeStream {
                backend: self.clone(),
                serial,
                info,
                format,
            }))
        }
    }

    struct FakeStream {
        backend: FakeBackend,
        serial: usize,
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
            let mut inner = self.backend.0.lock().unwrap();
            if let Some(live) = inner.live.iter_mut().find(|l| l.serial == self.serial) {
                live.running = running;
            }
        }
    }

    impl Drop for FakeStream {
        fn drop(&mut self) {
            let mut inner = self.backend.0.lock().unwrap();
            inner.live.retain(|l| l.serial != self.serial);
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

/// Devices that never finish opening, or finish too late, driven through the engine.
#[cfg(test)]
mod open_timeout_tests {
    use std::path::{Path, PathBuf};

    use super::fake::FakeBackend;
    use super::*;
    use crate::playback::test_support::write_wav;
    use crate::playback::{AudioEngine, PlayState, Player, PlayerEvent};

    const CD: Format = Format {
        rate: 44_100,
        channels: 2,
    };

    fn engine(timeout: Duration) -> (AudioEngine, FakeBackend) {
        let fake = FakeBackend::new(&[("speakers", CD), ("blackhole", CD)]);
        let player = AudioEngine::with_backend_and_timeout(Box::new(fake.clone()), timeout);
        (player, fake)
    }

    fn tone(dir: &Path, seconds: f32) -> PathBuf {
        let path = dir.join("tone.wav");
        write_wav(&path, 44_100, 2, seconds);
        path
    }

    fn eventually(what: &str, mut f: impl FnMut() -> bool) {
        let start = Instant::now();
        while !f() {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "timed out: {what}"
            );
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn next_event(events: &std::sync::mpsc::Receiver<PlayerEvent>) -> PlayerEvent {
        events.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    /// Frames holding sound rather than underrun silence.
    fn audible_frames(samples: &[f32]) -> usize {
        samples.iter().step_by(2).filter(|s| s.abs() > 1e-6).count()
    }

    #[test]
    fn a_device_that_never_opens_leaves_playback_on_the_previous_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 10.0);
        let timeout = Duration::from_millis(1500);
        let (player, fake) = engine(timeout);
        let _stuck = fake.stall("blackhole");
        player.play(&path).unwrap();
        let events = player.subscribe();

        // Play at twice real time while the switch waits: more than the one second the
        // ring buffer holds, so this only stays audible if the engine keeps decoding.
        let done = Arc::new(AtomicBool::new(false));
        let puller = thread::spawn({
            let (fake, done) = (fake.clone(), Arc::clone(&done));
            move || {
                let start = Instant::now();
                let mut pulled = 0;
                let mut heard = Vec::new();
                while !done.load(Ordering::Relaxed) {
                    let due = (start.elapsed().as_secs_f64() * 2.0 * 44_100.0) as usize;
                    heard.extend(fake.pull(due - pulled));
                    pulled = due;
                    thread::sleep(Duration::from_millis(5));
                }
                heard
            }
        });

        let start = Instant::now();
        let result = player.set_output_device(Some("blackhole"));
        let waited = start.elapsed();
        done.store(true, Ordering::Relaxed);
        let heard = puller.join().unwrap();

        assert!(
            matches!(&result, Err(PlayerError::OutputTimeout(d)) if d.contains("blackhole")),
            "{result:?}"
        );
        assert!(
            waited >= timeout && waited < timeout * 2,
            "gave up after {waited:?}"
        );
        assert!(
            audible_frames(&heard) > 66_150,
            "kept playing: {} frames heard",
            audible_frames(&heard)
        );
        assert!(matches!(
            next_event(&events),
            PlayerEvent::OutputFailed { device, message }
                if device.id == "blackhole" && message.contains("didn't open in time")
        ));
        assert_eq!(fake.live(), ["speakers"]);
        let status = player.status();
        assert_eq!(status.state, PlayState::Playing);
        assert_eq!(status.output_device, None);

        // Still responsive afterwards.
        player.pause();
        assert_eq!(player.status().state, PlayState::Paused);
        player.stop();
        assert_eq!(fake.live(), Vec::<String>::new());
    }

    #[test]
    fn a_device_that_opens_too_late_is_closed_and_never_takes_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 5.0);
        let (player, fake) = engine(Duration::from_millis(100));
        let gate = fake.stall("blackhole");
        player.play(&path).unwrap();
        let events = player.subscribe();

        assert!(matches!(
            player.set_output_device(Some("blackhole")),
            Err(PlayerError::OutputTimeout(_))
        ));
        gate.release();
        eventually("the late stream opens and closes", || {
            fake.opened() == 2 && fake.live() == ["speakers"]
        });
        assert!(matches!(
            next_event(&events),
            PlayerEvent::OutputFailed { .. }
        ));
        assert!(events.try_recv().is_err(), "no outputChanged");
        assert_eq!(player.status().output_device, None);
        eventually("audio still plays", || audible_frames(&fake.pull(441)) > 0);

        // The device works now.
        player.set_output_device(Some("blackhole")).unwrap();
        assert_eq!(fake.live(), ["blackhole"]);
    }

    #[test]
    fn play_fails_within_the_timeout_when_the_device_never_opens() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 1.0);
        let (player, fake) = engine(Duration::from_millis(100));
        let _stuck = fake.stall("blackhole");
        player.set_output_device(Some("blackhole")).unwrap();

        assert!(matches!(
            player.play(&path),
            Err(PlayerError::OutputTimeout(_))
        ));
        assert_eq!(player.status().state, PlayState::Stopped);
        assert_eq!(fake.live(), Vec::<String>::new());

        // The engine still answers, and plays once a working device is chosen.
        player.set_output_device(Some("speakers")).unwrap();
        player.play(&path).unwrap();
        assert_eq!(fake.current().as_deref(), Some("speakers"));
    }

    #[test]
    fn falling_back_to_a_default_that_never_opens_reports_the_output_lost() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 5.0);
        let (player, fake) = engine(Duration::from_millis(100));
        player.set_output_device(Some("blackhole")).unwrap();
        player.play(&path).unwrap();
        let events = player.subscribe();
        let gate = fake.stall("speakers");

        fake.unplug("blackhole");
        assert!(matches!(
            next_event(&events),
            PlayerEvent::OutputLost { message } if message.contains("didn't open in time")
        ));
        assert_eq!(player.status().state, PlayState::Paused);
        assert!(matches!(
            player.resume(),
            Err(PlayerError::OutputTimeout(_))
        ));

        gate.release();
        eventually("the late streams close", || {
            fake.opened() == 3 && fake.live().is_empty()
        });
        player.resume().unwrap();
        assert_eq!(fake.live(), ["speakers"]);
        assert_eq!(player.status().state, PlayState::Playing);
    }

    #[test]
    fn a_stuck_open_does_not_hold_up_shutting_the_engine_down() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 1.0);
        let (player, fake) = engine(Duration::from_millis(50));
        let _stuck = fake.stall("speakers");
        assert!(player.play(&path).is_err());
        let start = Instant::now();
        drop(player);
        assert!(start.elapsed() < Duration::from_secs(1));
    }
}
