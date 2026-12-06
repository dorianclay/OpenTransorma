//! The engine thread: owns the decoder and the output, and answers [`Player`] calls.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::convert::Converter;
use super::decode::{Decoder, Format};
use super::dsp::{Dsp, DspChain, GainChange};
use super::output::{
    Backend, Controls, CpalBackend, Failure, OPEN_TIMEOUT, Opener, Renderer, Stream, StreamState,
};
use super::{
    EqSettings, GainMode, Loudness, OutputDevice, PlayState, Player, PlayerError, PlayerEvent,
    PlayerStatus,
};

/// Audio buffered between the decoder and the device. Volume, pause and seek don't wait
/// for it to drain, so it can be generous; it rides out slow disks and network drives.
const BUFFER_SECONDS: usize = 1;
/// Packets decoded per turn of the engine loop before it checks for commands again.
const PACKETS_PER_TURN: usize = 8;
/// How often the engine looks at the output while it isn't decoding.
const TICK: Duration = Duration::from_millis(10);
/// After this long paused, the device itself is stopped, so the OS can idle.
const IDLE_AFTER: Duration = Duration::from_secs(2);

type Reply<T> = mpsc::Sender<T>;

enum Command {
    Play(PathBuf, Reply<Result<(), PlayerError>>),
    /// The next Song, already open.
    SetNext(Option<Box<Song>>, Reply<Result<(), PlayerError>>),
    Pause(Reply<()>),
    Resume(Reply<Result<(), PlayerError>>),
    Stop(Reply<()>),
    Seek(Duration, Reply<Result<(), PlayerError>>),
    SetVolume(f32, Reply<()>),
    Devices(Reply<Result<Vec<OutputDevice>, PlayerError>>),
    SetDevice(Option<String>, Reply<Result<(), PlayerError>>),
    /// Whether the ring buffer is as full as it will get (tests only).
    #[cfg(test)]
    Buffered(Reply<bool>),
}

/// The audio engine: Symphonia decoding, rubato resampling and cpal output, on a
/// thread of its own.
pub struct AudioEngine {
    commands: mpsc::Sender<Command>,
    shared: Arc<Shared>,
}

impl AudioEngine {
    /// Starts the engine thread. No audio device is opened until something plays.
    pub fn new() -> Self {
        Self::with_backend(Box::new(CpalBackend))
    }

    pub(crate) fn with_backend(backend: Box<dyn Backend>) -> Self {
        Self::with_backend_and_timeout(backend, OPEN_TIMEOUT)
    }

    /// `open_timeout` bounds how long opening an output device may take.
    pub(crate) fn with_backend_and_timeout(
        backend: Box<dyn Backend>,
        open_timeout: Duration,
    ) -> Self {
        let (commands, rx) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        let mut engine = Engine::new(Opener::new(backend, open_timeout), Arc::clone(&shared));
        thread::Builder::new()
            .name("playback".into())
            .spawn(move || engine.run(rx))
            .expect("failed to spawn the playback thread");
        Self { commands, shared }
    }

    fn request<T>(&self, command: impl FnOnce(Reply<T>) -> Command) -> Result<T, PlayerError> {
        let (reply, result) = mpsc::channel();
        self.commands
            .send(command(reply))
            .map_err(|_| PlayerError::EngineGone)?;
        result.recv().map_err(|_| PlayerError::EngineGone)
    }
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Player for AudioEngine {
    fn play(&self, path: &Path) -> Result<(), PlayerError> {
        self.request(|r| Command::Play(path.to_owned(), r))?
    }

    fn set_next(&self, path: Option<&Path>) -> Result<(), PlayerError> {
        // Open here, not on the engine thread, which must keep feeding the device
        // while a Cloud-only Song downloads.
        let song = match path {
            Some(path) => Some(Box::new(Song::new(path.to_owned(), Decoder::open(path)?))),
            None => None,
        };
        self.request(|r| Command::SetNext(song, r))?
    }

    fn pause(&self) {
        let _ = self.request(Command::Pause);
    }

    fn resume(&self) -> Result<(), PlayerError> {
        self.request(Command::Resume)?
    }

    fn stop(&self) {
        let _ = self.request(Command::Stop);
    }

    fn seek(&self, position: Duration) -> Result<(), PlayerError> {
        self.request(|r| Command::Seek(position, r))?
    }

    fn set_volume(&self, volume: f32) {
        let volume = if volume.is_nan() {
            0.0
        } else {
            volume.clamp(0.0, 1.0)
        };
        let _ = self.request(|r| Command::SetVolume(volume, r));
    }

    fn status(&self) -> PlayerStatus {
        self.shared.status()
    }

    fn output_devices(&self) -> Result<Vec<OutputDevice>, PlayerError> {
        self.request(Command::Devices)?
    }

    fn set_output_device(&self, id: Option<&str>) -> Result<(), PlayerError> {
        self.request(|r| Command::SetDevice(id.map(str::to_owned), r))?
    }

    fn subscribe(&self) -> mpsc::Receiver<PlayerEvent> {
        let (tx, rx) = mpsc::channel();
        self.shared.subscribers.lock().unwrap().push(tx);
        rx
    }

    fn set_normalization(&self, on: bool) {
        self.shared.dsp.controls.set_normalization(on);
    }

    fn set_eq(&self, eq: &EqSettings) {
        self.shared.dsp.controls.set_eq(eq);
    }

    fn set_gain_mode(&self, mode: GainMode) {
        self.shared.dsp.set_gain_mode(mode);
    }

    fn set_loudness(&self, path: &Path, loudness: Loudness) {
        self.shared.dsp.set_loudness(path, loudness);
    }
}

/// What the engine publishes for [`Player::status`] and [`Player::subscribe`].
#[derive(Default)]
struct Shared {
    status: Mutex<Published>,
    subscribers: Mutex<Vec<mpsc::Sender<PlayerEvent>>>,
    /// Normalization and EQ settings, and Songs' loudness.
    dsp: Dsp,
}

struct Published {
    status: PlayerStatus,
    clock: Option<Clock>,
}

impl Default for Published {
    fn default() -> Self {
        Self {
            status: PlayerStatus {
                state: PlayState::Stopped,
                path: None,
                position_ms: 0,
                duration_ms: None,
                volume: 1.0,
                output_device: None,
            },
            clock: None,
        }
    }
}

impl Shared {
    fn status(&self) -> PlayerStatus {
        let published = self.status.lock().unwrap();
        let mut status = published.status.clone();
        if let Some(clock) = &published.clock {
            let ms = clock.position().as_millis() as u64;
            status.position_ms = status.duration_ms.map_or(ms, |d| ms.min(d));
        }
        status
    }

    fn update(&self, f: impl FnOnce(&mut Published)) {
        f(&mut self.status.lock().unwrap());
    }

    fn emit(&self, event: PlayerEvent) {
        self.subscribers
            .lock()
            .unwrap()
            .retain(|s| s.send(event.clone()).is_ok());
    }
}

/// Turns the output's count of samples played into a position in the Song.
#[derive(Clone)]
struct Clock {
    /// The Song position of the sample written at `mark`.
    base: Duration,
    mark: u64,
    format: Format,
    state: Arc<StreamState>,
}

impl Clock {
    fn position(&self) -> Duration {
        let samples = self.state.read().saturating_sub(self.mark);
        let frames = samples / self.format.channels as u64;
        self.base + Duration::from_secs_f64(frames as f64 / f64::from(self.format.rate))
    }
}

/// An open output device with the ring buffer that feeds it.
struct Output {
    stream: Box<dyn Stream>,
    producer: rtrb::Producer<f32>,
    /// Song gains for the DSP slot, each from a position in the stream.
    gains: rtrb::Producer<GainChange>,
    state: Arc<StreamState>,
    format: Format,
    /// Samples written to the ring buffer so far.
    written: u64,
    running: bool,
}

impl Output {
    /// Writes as much of `samples` as fits, in whole frames. Returns how many were written.
    fn write(&mut self, samples: &[f32]) -> usize {
        let ch = self.format.channels;
        let n = (self.producer.slots() / ch * ch).min(samples.len());
        if n == 0 {
            return 0;
        }
        if let Ok(chunk) = self.producer.write_chunk_uninit(n) {
            chunk.fill_from_iter(samples[..n].iter().copied());
            self.written += n as u64;
            n
        } else {
            0
        }
    }

    /// Drops everything buffered but not yet heard.
    /// Drops the audio not yet heard; what is written next plays at `song_gain`. The
    /// gain is restated so a change queued for audio that is dropped (a next Song
    /// taken back) can't apply to what replaces it.
    fn flush(&mut self, song_gain: f32) {
        let change = GainChange {
            at: self.written,
            gain: song_gain,
        };
        if self.gains.push(change).is_err() {
            log::warn!("the DSP slot's gain queue is full");
        }
        self.state.discard_until(self.written);
    }

    /// Queues `gain` to apply from stream position `at`.
    fn gain_from(&mut self, at: u64, gain: f32) {
        if self.gains.push(GainChange { at, gain }).is_err() {
            log::warn!("the DSP slot's gain queue is full");
        }
    }

    fn drained(&self) -> bool {
        self.state.read() >= self.written
    }
}

/// A Song being played, or lined up to play next.
///
/// For a gapless change of Song, the next Song's audio is written to the ring buffer
/// right after the current one's, through the same converter when the sample rates
/// match, so the resampler (if any) runs on as one unbroken stream.
struct Song {
    path: PathBuf,
    decoder: Decoder,
    converter: Option<Converter>,
    decoded: Vec<f32>,
    /// Converted audio waiting for room in the ring buffer.
    pending: Vec<f32>,
    pending_pos: usize,
    /// The decoder has reached the end; only `pending` is left.
    decoded_all: bool,
    /// The converter's held-back tail has been flushed into `pending`, or handed on
    /// to the next Song.
    flushed: bool,
}

impl Song {
    fn new(path: PathBuf, decoder: Decoder) -> Self {
        Self {
            path,
            decoder,
            converter: None,
            decoded: Vec::new(),
            pending: Vec::new(),
            pending_pos: 0,
            decoded_all: false,
            flushed: false,
        }
    }

    fn seek(&mut self, position: Duration) -> Result<(), PlayerError> {
        let at_end = self.decoder.duration().is_some_and(|d| position >= d);
        if !at_end {
            self.decoder.seek(position)?;
        }
        if let Some(c) = &mut self.converter {
            c.reset();
        }
        self.pending.clear();
        self.pending_pos = 0;
        self.decoded_all = at_end;
        self.flushed = false;
        Ok(())
    }

    /// Back to the start, with no converter (the next Song gets the current one's).
    fn rewind(&mut self) -> Result<(), PlayerError> {
        self.converter = None;
        self.seek(Duration::ZERO)
    }

    /// Everything decoded has been written; the converter's tail may remain.
    fn written_all(&self) -> bool {
        self.decoded_all && self.pending_pos >= self.pending.len()
    }

    /// Every sample of the Song has been written to the ring buffer (or handed on).
    fn done(&self) -> bool {
        self.written_all() && self.flushed
    }

    /// Flushes the converter's tail, at the end of the Song with nothing after it.
    fn flush(&mut self) {
        self.pending.clear();
        self.pending_pos = 0;
        if let Some(c) = &mut self.converter {
            c.finish(&mut self.pending);
        }
        self.flushed = true;
    }

    /// Moves audio towards the device. Returns false when it can't make progress now
    /// (the ring buffer is full, or everything has been written).
    fn pump(&mut self, output: &mut Output) -> Result<bool, PlayerError> {
        if self.pending_pos < self.pending.len() {
            let n = output.write(&self.pending[self.pending_pos..]);
            self.pending_pos += n;
            return Ok(n > 0);
        }
        if self.decoded_all {
            return Ok(false);
        }
        self.pending.clear();
        self.pending_pos = 0;
        self.decoded.clear();
        match self.decoder.next_chunk(&mut self.decoded)? {
            Some(format) => {
                let to = output.format;
                let slot = &mut self.converter;
                if !slot.as_mut().is_some_and(|c| c.continue_with(format)) {
                    // A different sample rate, from the previous Song or mid-Song: play
                    // out what the old converter holds, then start a new one.
                    if let Some(old) = slot {
                        old.finish(&mut self.pending);
                    }
                    *slot = Some(Converter::new(format, to));
                }
                let converter = slot.as_mut().expect("a converter for this format");
                converter.process(&self.decoded, &mut self.pending);
            }
            // The converter's tail waits: it may carry on into the next Song.
            None => self.decoded_all = true,
        }
        Ok(true)
    }
}

struct Engine {
    backend: Opener,
    shared: Arc<Shared>,
    controls: Arc<Controls>,
    /// The user's chosen output device; `None` follows the system default.
    device: Option<String>,
    output: Option<Output>,
    /// The Song heard now.
    song: Option<Song>,
    /// The Song to carry on into ([`Player::set_next`]).
    next: Option<Song>,
    /// Once `song` has been written in full and `next` follows it in the ring buffer:
    /// the sample count (in [`Output::written`] terms) where `next` begins.
    boundary: Option<u64>,
    /// The current Song's normalization gain (linear).
    song_gain: f32,
    /// The next Song's, from when it is lined up.
    next_gain: f32,
    paused_since: Option<Instant>,
}

impl Engine {
    fn new(backend: Opener, shared: Arc<Shared>) -> Self {
        Self {
            backend,
            shared,
            controls: Arc::new(Controls::new(1.0)),
            device: None,
            output: None,
            song: None,
            next: None,
            boundary: None,
            song_gain: 1.0,
            next_gain: 1.0,
            paused_since: None,
        }
    }

    fn run(&mut self, rx: mpsc::Receiver<Command>) {
        loop {
            let command = if self.can_pump() {
                match rx.try_recv() {
                    Ok(c) => Some(c),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => return,
                }
            } else if self.song.is_some() {
                match rx.recv_timeout(TICK) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => return,
                }
            };
            if let Some(command) = command {
                self.handle(command);
            }
            self.tick();
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Play(path, reply) => {
                let _ = reply.send(self.play(path));
            }
            Command::SetNext(song, reply) => {
                let _ = reply.send(self.set_next(song));
            }
            Command::Pause(reply) => {
                self.pause();
                let _ = reply.send(());
            }
            Command::Resume(reply) => {
                let _ = reply.send(self.resume());
            }
            Command::Stop(reply) => {
                self.stop();
                let _ = reply.send(());
            }
            Command::Seek(position, reply) => {
                let _ = reply.send(self.seek(position));
            }
            Command::SetVolume(volume, reply) => {
                self.controls.set_volume(volume);
                self.shared.update(|p| p.status.volume = volume);
                let _ = reply.send(());
            }
            Command::Devices(reply) => {
                let _ = reply.send(self.backend.devices());
            }
            Command::SetDevice(id, reply) => {
                let _ = reply.send(self.set_device(id));
            }
            #[cfg(test)]
            Command::Buffered(reply) => {
                let _ = reply.send(!self.can_pump());
            }
        }
    }

    fn play(&mut self, path: PathBuf) -> Result<(), PlayerError> {
        let decoder = match Decoder::open(&path) {
            Ok(d) => d,
            Err(e) => {
                self.stop();
                return Err(e);
            }
        };
        let duration = decoder.duration();
        self.song_gain = self.shared.dsp.song_gain(&path);
        self.song = Some(Song::new(path.clone(), decoder));
        self.next = None;
        self.boundary = None;
        self.controls.set_paused(false);
        self.paused_since = None;
        if let Err(e) = self.ensure_output() {
            self.stop();
            return Err(e);
        }
        let output = self.output.as_mut().expect("output just opened");
        // The new Song's gain starts where its audio will.
        output.flush(self.song_gain);
        if !output.running {
            output.stream.set_running(true);
            output.running = true;
        }
        let clock = Clock {
            base: Duration::ZERO,
            mark: output.written,
            format: output.format,
            state: Arc::clone(&output.state),
        };
        self.shared.update(|p| {
            p.status.state = PlayState::Playing;
            p.status.path = Some(path.clone());
            p.status.position_ms = 0;
            p.status.duration_ms = duration.map(|d| d.as_millis() as u64);
            p.clock = Some(clock);
        });
        self.shared.emit(PlayerEvent::Started { path });
        Ok(())
    }

    fn set_next(&mut self, song: Option<Box<Song>>) -> Result<(), PlayerError> {
        if self.song.is_none() {
            return Ok(());
        }
        if self.boundary.is_some() {
            // The old next Song is already buffered behind this one: take it back by
            // picking this one up again where it is heard.
            self.seek(self.position())?;
        }
        if let Some(next) = &song {
            self.next_gain = self.shared.dsp.song_gain(&next.path);
        }
        self.next = song.map(|s| *s);
        Ok(())
    }

    /// Takes back a next Song already written after the current one, so the current
    /// one can be written again from somewhere else.
    fn unwrite_next(&mut self) {
        if self.boundary.take().is_some()
            && let Some(next) = &mut self.next
            && let Err(e) = next.rewind()
        {
            log::warn!("forgetting the next Song: {e}");
            log::debug!("forgot the next Song, {}", next.path.display());
            self.next = None;
        }
    }

    fn pause(&mut self) {
        if self.song.is_none() || self.paused_since.is_some() {
            return;
        }
        self.controls.set_paused(true);
        self.paused_since = Some(Instant::now());
        self.shared.update(|p| p.status.state = PlayState::Paused);
    }

    fn resume(&mut self) -> Result<(), PlayerError> {
        if self.song.is_none() || self.paused_since.is_none() {
            return Ok(());
        }
        if self.output.is_none() {
            // The output was lost while paused: open one and carry on from here.
            self.reopen()?;
        }
        let output = self.output.as_mut().expect("output is open");
        if !output.running {
            output.stream.set_running(true);
            output.running = true;
        }
        self.controls.set_paused(false);
        self.paused_since = None;
        self.shared.update(|p| p.status.state = PlayState::Playing);
        Ok(())
    }

    fn stop(&mut self) {
        self.song = None;
        self.next = None;
        self.boundary = None;
        self.output = None;
        self.paused_since = None;
        self.controls.set_paused(false);
        self.shared.update(|p| {
            p.status.state = PlayState::Stopped;
            p.status.path = None;
            p.status.position_ms = 0;
            p.status.duration_ms = None;
            p.clock = None;
        });
    }

    fn seek(&mut self, position: Duration) -> Result<(), PlayerError> {
        let Some(song) = &mut self.song else {
            return Ok(());
        };
        let position = song
            .decoder
            .duration()
            .map_or(position, |d| position.min(d));
        song.seek(position)?;
        self.unwrite_next();
        if let Some(output) = &mut self.output {
            output.flush(self.song_gain);
            let clock = Clock {
                base: position,
                mark: output.written,
                format: output.format,
                state: Arc::clone(&output.state),
            };
            self.shared.update(|p| p.clock = Some(clock));
        } else {
            // No output (it was lost): remember where to resume from.
            self.shared.update(|p| {
                if let Some(clock) = &mut p.clock {
                    clock.base = position;
                    clock.mark = clock.state.read();
                }
            });
        }
        Ok(())
    }

    fn set_device(&mut self, id: Option<String>) -> Result<(), PlayerError> {
        let devices = self.backend.devices()?;
        let target = match &id {
            Some(id) => Some(
                devices
                    .into_iter()
                    .find(|d| &d.id == id)
                    .ok_or_else(|| PlayerError::UnknownDevice(id.clone()))?,
            ),
            None => devices.into_iter().find(|d| d.is_default),
        };
        let previous = std::mem::replace(&mut self.device, id.clone());
        if self.output.is_some()
            && let Err(e) = self.reopen()
        {
            // The working output stays open until the new one is: playback carries on.
            log::warn!("couldn't switch the audio output: {e}");
            self.device = previous;
            if let Some(device) = target {
                self.shared.emit(PlayerEvent::OutputFailed {
                    device,
                    message: e.to_string(),
                });
            }
            return Err(e);
        }
        self.shared.update(|p| p.status.output_device = id);
        Ok(())
    }

    /// The position heard so far in the current Song.
    fn position(&self) -> Duration {
        self.shared
            .status
            .lock()
            .unwrap()
            .clock
            .as_ref()
            .map_or(Duration::ZERO, Clock::position)
    }

    fn ensure_output(&mut self) -> Result<(), PlayerError> {
        if self.output.is_none() {
            self.output = Some(self.open_output()?);
        }
        Ok(())
    }

    /// Opens an output on the chosen device (or the default), giving up after the open
    /// timeout. The current output, if any, keeps playing meanwhile.
    fn open_output(&mut self) -> Result<Output, PlayerError> {
        let controls = Arc::clone(&self.controls);
        let dsp = Arc::clone(&self.shared.dsp.controls);
        let song_gain = self.song_gain;
        let pending = self.backend.open(self.device.as_deref(), move |format| {
            let capacity = format.rate as usize * format.channels * BUFFER_SECONDS;
            let (producer, consumer) = rtrb::RingBuffer::new(capacity);
            let state = Arc::new(StreamState::default());
            let (chain, gains) = DspChain::new(format, Arc::clone(&dsp), song_gain);
            let renderer = Renderer::new(
                consumer,
                format,
                Arc::clone(&controls),
                Arc::clone(&state),
                chain,
            );
            (renderer, (producer, gains, state))
        });
        let (stream, (producer, gains, state)) = loop {
            if let Some(opened) = pending.wait(TICK) {
                break opened?;
            }
            self.feed();
        };
        let format = stream.format();
        Ok(Output {
            stream,
            producer,
            gains,
            state,
            format,
            written: 0,
            running: true,
        })
    }

    /// Keeps the current output supplied while waiting for another to open. Ending and
    /// errors are left to [`Engine::tick`].
    fn feed(&mut self) {
        if let (Some(song), Some(output)) = (&mut self.song, &mut self.output) {
            for _ in 0..PACKETS_PER_TURN {
                if !matches!(song.pump(output), Ok(true)) {
                    break;
                }
            }
        }
    }

    /// Opens a new output (on the chosen device, or the default), then closes the old
    /// one, if any, and picks the Song up again where it was heard.
    fn reopen(&mut self) -> Result<(), PlayerError> {
        let new = self.open_output()?;
        let position = self.position();
        let old = self.output.replace(new).map(|o| o.stream.device());
        let output = self.output.as_mut().expect("output just opened");
        if self.paused_since.is_some() {
            output.stream.set_running(false);
            output.running = false;
        }
        let device = output.stream.device();
        let clock = Clock {
            base: position,
            mark: 0,
            format: output.format,
            state: Arc::clone(&output.state),
        };
        if let Some(song) = &mut self.song {
            song.converter = None;
            song.seek(position)?;
        }
        self.unwrite_next();
        self.shared.update(|p| p.clock = Some(clock));
        if old.as_ref() != Some(&device) {
            self.shared.emit(PlayerEvent::OutputChanged { device });
        }
        Ok(())
    }

    /// The Song whose audio is being written: the next one once the current one has
    /// been written in full.
    fn writing(&self) -> Option<&Song> {
        if self.boundary.is_some() {
            self.next.as_ref()
        } else {
            self.song.as_ref()
        }
    }

    fn can_pump(&self) -> bool {
        let Some(song) = self.writing() else {
            return false;
        };
        let Some(output) = &self.output else {
            return false;
        };
        // The current Song, written in full, still has its converter's tail to flush or
        // hand on; the next one's waits until it is the current one.
        let has_audio = if self.boundary.is_some() {
            !song.written_all()
        } else {
            !song.done()
        };
        has_audio && output.producer.slots() >= output.format.channels
    }

    fn tick(&mut self) {
        self.check_output();
        self.advance_if_heard();
        self.line_up_next();

        let Some(output) = &mut self.output else {
            return;
        };
        let writing = if self.boundary.is_some() {
            self.next.as_mut()
        } else {
            self.song.as_mut()
        };
        let Some(writing) = writing else { return };
        let mut failure = None;
        for _ in 0..PACKETS_PER_TURN {
            match writing.pump(output) {
                Ok(true) => continue,
                Ok(false) => break,
                Err(e) => {
                    failure = Some((writing.path.clone(), e));
                    break;
                }
            }
        }
        let ended = self
            .song
            .as_ref()
            .filter(|s| s.done() && self.next.is_none() && output.drained())
            .map(|s| s.path.clone());

        // The event goes out before the status says stopped, so anyone who sees the
        // player stopped also finds the event waiting.
        if let Some((path, e)) = failure {
            log::warn!("stopping a Song: {e}");
            log::debug!("stopped {}", path.display());
            self.shared.emit(PlayerEvent::Failed {
                path,
                message: e.to_string(),
            });
            self.stop();
        } else if let Some(path) = ended {
            self.shared.emit(PlayerEvent::Ended { path });
            self.stop();
        } else if let Some(since) = self.paused_since
            && output.running
            && since.elapsed() >= IDLE_AFTER
        {
            output.stream.set_running(false);
            output.running = false;
        }
    }

    /// Once the current Song has been written in full: lines the next one up behind
    /// it, handing it the converter so the audio runs on unbroken, or (with no next
    /// Song) flushes the converter's tail.
    fn line_up_next(&mut self) {
        let (Some(song), Some(output)) = (&mut self.song, &mut self.output) else {
            return;
        };
        if self.boundary.is_some() || !song.written_all() {
            return;
        }
        match &mut self.next {
            Some(next) => {
                // What the converter still holds of this Song comes out first, ahead
                // of the next Song's audio.
                let held = song.converter.as_ref().map_or(0, Converter::held_back);
                next.converter = song.converter.take();
                song.flushed = true;
                let boundary = output.written + held * output.format.channels as u64;
                // The next Song's gain starts with its first sample.
                output.gain_from(boundary, self.next_gain);
                self.boundary = Some(boundary);
            }
            None if !song.flushed => song.flush(),
            None => {}
        }
    }

    /// Makes the next Song the current one once its first sample has been heard.
    fn advance_if_heard(&mut self) {
        let (Some(boundary), Some(output)) = (self.boundary, &self.output) else {
            return;
        };
        if output.state.read() < boundary {
            return;
        }
        let clock = Clock {
            base: Duration::ZERO,
            mark: boundary,
            format: output.format,
            state: Arc::clone(&output.state),
        };
        self.boundary = None;
        // A boundary is only set with both Songs present.
        let (Some(song), Some(previous)) = (self.next.take(), self.song.take()) else {
            return;
        };
        let from = previous.path;
        let path = song.path.clone();
        let duration = song.decoder.duration();
        self.song = Some(song);
        self.song_gain = self.next_gain;
        self.shared.update(|p| {
            p.status.path = Some(path.clone());
            p.status.duration_ms = duration.map(|d| d.as_millis() as u64);
            p.status.position_ms = 0;
            p.clock = Some(clock);
        });
        self.shared.emit(PlayerEvent::Advanced { from, path });
    }

    /// Reacts to the output device going away or being rerouted by the OS.
    fn check_output(&mut self) {
        let Some(output) = &self.output else { return };
        match output.state.take_failure() {
            None => {}
            Some(Failure::Rerouted) => {
                let device = self
                    .backend
                    .devices()
                    .ok()
                    .and_then(|ds| ds.into_iter().find(|d| d.is_default));
                if let Some(device) = device {
                    self.shared.emit(PlayerEvent::OutputChanged { device });
                }
            }
            Some(Failure::Lost) => {
                // Close the lost output first; the new one may be on the same device.
                self.output = None;
                let position = self.position();
                if let Err(e) = self.reopen() {
                    log::warn!("no audio output: {e}");
                    self.output = None;
                    if self.paused_since.is_none() {
                        self.controls.set_paused(true);
                        self.paused_since = Some(Instant::now());
                    }
                    self.shared.update(|p| {
                        p.status.state = PlayState::Paused;
                        if let Some(clock) = &mut p.clock {
                            clock.base = position;
                            clock.mark = clock.state.read();
                        }
                    });
                    self.shared.emit(PlayerEvent::OutputLost {
                        message: e.to_string(),
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::decode::tests::{
        FIXTURE_AMPLITUDE, FIXTURES, GAPLESS_PAIRS, GAPLESS_SPLIT, assert_rejoins, fixture,
        gapless_sine,
    };
    use crate::playback::output::fake::FakeBackend;
    use crate::playback::test_support::write_wav;

    const CD: Format = Format {
        rate: 44_100,
        channels: 2,
    };
    const DAT: Format = Format {
        rate: 48_000,
        channels: 2,
    };

    /// An engine with normalization and the limiter off: these tests check what the
    /// engine plays, sample for sample. The fixtures have no loudness information
    /// (which would get a typical cut), and the limiter's look-ahead delays everything.
    /// Both have their own tests in `gain.rs`, `dsp.rs` and below.
    fn engine(devices: &[(&str, Format)]) -> (AudioEngine, FakeBackend) {
        let (engine, fake) = engine_with_dsp(devices);
        engine.set_normalization(false);
        engine
            .shared
            .dsp
            .controls
            .without_limiter
            .store(true, std::sync::atomic::Ordering::Relaxed);
        (engine, fake)
    }

    fn engine_with_dsp(devices: &[(&str, Format)]) -> (AudioEngine, FakeBackend) {
        let fake = FakeBackend::new(devices);
        (AudioEngine::with_backend(Box::new(fake.clone())), fake)
    }

    /// Waits for the engine thread to catch up with something.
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

    /// Waits until the decoder has filled the buffer, so pulls don't underrun.
    fn buffered(player: &AudioEngine) {
        eventually("the buffer fills", || {
            player.request(Command::Buffered).unwrap()
        });
    }

    /// Pulls audio like a device would, until `done` or a time limit.
    fn play_until(fake: &FakeBackend, mut done: impl FnMut() -> bool) -> Vec<f32> {
        let mut heard = Vec::new();
        let start = Instant::now();
        while !done() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "timed out playing"
            );
            heard.extend(fake.pull(512));
            thread::sleep(Duration::from_millis(1));
        }
        heard
    }

    /// How many frames of a sine of `amplitude` the audio holds, by its energy. Robust
    /// to fades, codec priming and underrun gaps.
    fn tone_frames(samples: &[f32], channels: usize, amplitude: f32) -> usize {
        let energy: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        (energy / (channels as f64 * f64::from(amplitude).powi(2) / 2.0)) as usize
    }

    fn tone(dir: &Path, seconds: f32) -> PathBuf {
        let path = dir.join("tone.wav");
        write_wav(&path, 44_100, 2, seconds);
        path
    }

    #[test]
    fn the_limiters_look_ahead_doesnt_cut_the_end_of_a_song() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 0.5);
        let (player, fake) = engine_with_dsp(&[("speakers", CD)]);
        player.set_normalization(false);
        player.play(&path).unwrap();

        // In small pulls, so the engine can see the ring buffer drain well before the
        // look-ahead has let the last frames out.
        let mut heard = Vec::new();
        let start = Instant::now();
        while player.status().state != PlayState::Stopped {
            assert!(start.elapsed() < Duration::from_secs(20), "timed out");
            buffered(&player);
            heard.extend(fake.pull(16));
        }
        // Every frame comes out, each delayed by the look-ahead: the last of the
        // 22 050 is still heard before the player reports the end.
        let latency = super::super::dsp::limiter_latency_frames(CD);
        let last = heard.iter().rposition(|s| s.abs() > 1e-4).unwrap() / 2;
        assert_eq!(last, 22_049 + latency);
        assert!(heard[..latency * 2].iter().all(|&s| s == 0.0));
    }

    #[test]
    fn plays_every_format_to_the_end() {
        for name in FIXTURES {
            let (player, fake) = engine(&[("speakers", DAT)]);
            let events = player.subscribe();
            let path = fixture(name);
            player.play(&path).unwrap();
            assert_eq!(
                events.recv().unwrap(),
                PlayerEvent::Started { path: path.clone() }
            );

            let heard = play_until(&fake, || player.status().state == PlayState::Stopped);
            // Half a second of the fixtures' tone, at 48 kHz. (MP3 at 64 kb/s loses
            // about a tenth of the tone's energy in encoding.)
            let frames = tone_frames(&heard, 2, FIXTURE_AMPLITUDE);
            assert!(
                (21_000..=25_000).contains(&frames),
                "{name}: {frames} frames of tone"
            );
            assert_eq!(
                events.recv().unwrap(),
                PlayerEvent::Ended { path },
                "{name}"
            );
            assert_eq!(fake.current(), None, "{name}: the output closes at the end");
        }
    }

    #[test]
    fn reports_position_and_duration_as_heard() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 2.0);
        let (player, fake) = engine(&[("speakers", CD)]);
        player.play(&path).unwrap();

        let status = player.status();
        assert_eq!(status.state, PlayState::Playing);
        assert_eq!(status.path.as_deref(), Some(path.as_path()));
        assert_eq!(status.duration_ms, Some(2000));
        assert_eq!(status.position_ms, 0);

        buffered(&player);
        fake.pull(4410);
        let position = player.status().position_ms;
        assert!((99..=101).contains(&position), "{position} ms");
    }

    #[test]
    fn pause_holds_the_position_and_resume_continues() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 2.0);
        let (player, fake) = engine(&[("speakers", CD)]);
        player.play(&path).unwrap();
        buffered(&player);
        fake.pull(4410);

        player.pause();
        assert_eq!(player.status().state, PlayState::Paused);
        fake.pull(4410); // the fade-out
        let held = player.status().position_ms;
        fake.pull(44_100);
        assert_eq!(player.status().position_ms, held);
        assert!(fake.pull(100).iter().all(|&s| s == 0.0));

        player.resume().unwrap();
        assert_eq!(player.status().state, PlayState::Playing);
        fake.pull(4410);
        assert!(player.status().position_ms > held);
    }

    #[test]
    fn seeks_while_playing_and_while_paused() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 3.0);
        let (player, fake) = engine(&[("speakers", CD)]);
        player.play(&path).unwrap();
        buffered(&player);
        fake.pull(4410);

        player.seek(Duration::from_millis(2500)).unwrap();
        assert_eq!(player.status().position_ms, 2500);
        eventually("the decoder refills", || {
            fake.pull(441);
            player.status().position_ms >= 2510
        });

        player.pause();
        player.seek(Duration::from_millis(1000)).unwrap();
        assert_eq!(player.status().position_ms, 1000);
        assert_eq!(player.status().state, PlayState::Paused);

        // Seeking past the end plays nothing more and ends the Song.
        player.resume().unwrap();
        player.seek(Duration::from_secs(60)).unwrap();
        assert_eq!(player.status().position_ms, 3000);
        play_until(&fake, || player.status().state == PlayState::Stopped);
    }

    #[test]
    fn plays_only_the_audio_after_the_seek_point() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 1.0);
        let (player, fake) = engine(&[("speakers", CD)]);
        player.play(&path).unwrap();
        buffered(&player);
        player.seek(Duration::from_millis(900)).unwrap();

        let heard = play_until(&fake, || player.status().state == PlayState::Stopped);
        let frames = tone_frames(&heard, 2, 0.5);
        assert!((4_000..=4_500).contains(&frames), "{frames} frames of tone");
    }

    #[test]
    fn volume_scales_the_output() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 1.0);
        let (player, fake) = engine(&[("speakers", CD)]);
        player.set_volume(0.25);
        player.play(&path).unwrap();
        buffered(&player);
        let peak = fake.pull(4410).iter().fold(0.0f32, |m, s| m.max(s.abs()));
        // The tone peaks at 0.5.
        assert!((peak - 0.125).abs() < 0.01, "peak {peak}");
        assert_eq!(player.status().volume, 0.25);

        player.set_volume(7.0);
        assert_eq!(player.status().volume, 1.0, "clamped");
    }

    #[test]
    fn switches_output_device_mid_song_without_losing_the_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 2.0);
        let (player, fake) = engine(&[("speakers", CD), ("usb", DAT)]);
        let devices = player.output_devices().unwrap();
        assert_eq!(devices.len(), 2);
        assert!(devices[0].is_default);

        player.play(&path).unwrap();
        let events = player.subscribe();
        buffered(&player);
        fake.pull(22_050);
        let before = player.status().position_ms;

        player.set_output_device(Some("usb")).unwrap();
        assert_eq!(fake.current().as_deref(), Some("usb"));
        let status = player.status();
        assert_eq!(status.output_device.as_deref(), Some("usb"));
        assert_eq!(status.position_ms, before);
        assert!(matches!(
            events.recv().unwrap(),
            PlayerEvent::OutputChanged { device } if device.id == "usb"
        ));

        // The new device runs at 48 kHz: 4800 frames are 100 ms.
        buffered(&player);
        fake.pull(4800);
        let after = player.status().position_ms;
        assert!(
            (before + 99..=before + 101).contains(&after),
            "{before} → {after}"
        );

        assert!(matches!(
            player.set_output_device(Some("nope")),
            Err(PlayerError::UnknownDevice(_))
        ));
        player.set_output_device(None).unwrap();
        assert_eq!(fake.current().as_deref(), Some("speakers"));
    }

    #[test]
    fn a_chosen_device_applies_to_the_next_song() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 0.1);
        let (player, fake) = engine(&[("speakers", CD), ("usb", DAT)]);
        player.set_output_device(Some("usb")).unwrap();
        assert_eq!(fake.current(), None, "nothing opens until something plays");
        player.play(&path).unwrap();
        assert_eq!(fake.current().as_deref(), Some("usb"));
    }

    #[test]
    fn falls_back_to_the_default_device_when_the_chosen_one_is_unplugged() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 2.0);
        let (player, fake) = engine(&[("speakers", CD), ("usb", DAT)]);
        player.set_output_device(Some("usb")).unwrap();
        player.play(&path).unwrap();
        let events = player.subscribe();
        buffered(&player);
        fake.pull(4800);

        fake.unplug("usb");
        eventually("playback moves", || {
            fake.current().as_deref() == Some("speakers")
        });
        assert!(matches!(
            events.recv().unwrap(),
            PlayerEvent::OutputChanged { device } if device.id == "speakers"
        ));
        assert_eq!(player.status().state, PlayState::Playing);
        assert!((95..=105).contains(&player.status().position_ms));
    }

    #[test]
    fn pauses_when_no_output_device_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 2.0);
        let (player, fake) = engine(&[("speakers", CD)]);
        player.play(&path).unwrap();
        let events = player.subscribe();

        fake.unplug("speakers");
        assert!(matches!(
            events.recv().unwrap(),
            PlayerEvent::OutputLost { .. }
        ));
        assert_eq!(player.status().state, PlayState::Paused);
        assert!(matches!(player.resume(), Err(PlayerError::NoOutputDevice)));
        assert_eq!(player.status().state, PlayState::Paused);
    }

    #[test]
    fn a_long_pause_stops_the_device() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 1.0);
        let (player, fake) = engine(&[("speakers", CD)]);
        player.play(&path).unwrap();
        player.pause();
        eventually("the device stops", || !fake.running());
        player.resume().unwrap();
        assert!(fake.running());
    }

    #[test]
    fn playing_a_bad_file_fails_and_stops() {
        let dir = tempfile::tempdir().unwrap();
        let good = tone(dir.path(), 1.0);
        let bad = dir.path().join("bad.mp3");
        std::fs::write(&bad, b"not audio").unwrap();
        let (player, fake) = engine(&[("speakers", CD)]);
        player.play(&good).unwrap();

        assert!(matches!(
            player.play(&bad),
            Err(PlayerError::Unsupported(_))
        ));
        assert_eq!(player.status().state, PlayState::Stopped);
        assert_eq!(fake.current(), None);
    }

    #[test]
    fn a_truncated_file_plays_what_it_has_then_ends() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 1.0);
        let bytes = std::fs::read(&path).unwrap();
        // The header still promises a full second.
        std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();

        let (player, fake) = engine(&[("speakers", CD)]);
        let events = player.subscribe();
        player.play(&path).unwrap();
        let heard = play_until(&fake, || player.status().state == PlayState::Stopped);
        events.recv().unwrap(); // Started
        assert_eq!(events.recv().unwrap(), PlayerEvent::Ended { path });
        let frames = tone_frames(&heard, 2, 0.5);
        assert!(
            (21_000..=22_100).contains(&frames),
            "{frames} frames of tone"
        );
    }

    #[test]
    fn stop_closes_the_output() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 1.0);
        let (player, fake) = engine(&[("speakers", CD)]);
        player.play(&path).unwrap();
        player.stop();
        assert_eq!(player.status().state, PlayState::Stopped);
        assert_eq!(player.status().path, None);
        assert_eq!(fake.current(), None);
        // Stopped: these do nothing.
        player.pause();
        player.seek(Duration::from_secs(1)).unwrap();
        player.resume().unwrap();
        assert_eq!(player.status().state, PlayState::Stopped);
    }

    /// Pulls audio like a device would, but only once the engine has buffered all it
    /// can, so slow decoding in debug builds never underruns into false gaps.
    fn play_steadily_to_the_end(player: &AudioEngine, fake: &FakeBackend) -> Vec<f32> {
        let mut heard = Vec::new();
        let start = Instant::now();
        while player.status().state != PlayState::Stopped {
            assert!(start.elapsed() < Duration::from_secs(20), "timed out");
            buffered(player);
            heard.extend(fake.pull(512));
        }
        heard
    }

    fn left_channel(samples: &[f32]) -> Vec<f32> {
        samples.iter().step_by(2).copied().collect()
    }

    #[test]
    fn plays_split_songs_as_one_unbroken_sine() {
        // At the Songs' own rate, and resampled to 48 kHz.
        for device in [CD, DAT] {
            for (a, b, tolerance) in GAPLESS_PAIRS {
                let (a, b) = (fixture(a), fixture(b));
                let (player, fake) = engine(&[("speakers", device)]);
                let events = player.subscribe();
                player.play(&a).unwrap();
                player.set_next(Some(&b)).unwrap();

                let heard = left_channel(&play_steadily_to_the_end(&player, &fake));
                let name = format!("{} at {} Hz", a.display(), device.rate);
                let join = GAPLESS_SPLIT * device.rate as usize / 44_100;
                assert_rejoins(&name, &heard, device.rate, join, *tolerance);

                let events: Vec<_> = events.try_iter().collect();
                assert_eq!(
                    events,
                    [
                        PlayerEvent::Started { path: a.clone() },
                        PlayerEvent::Advanced {
                            from: a,
                            path: b.clone()
                        },
                        PlayerEvent::Ended { path: b },
                    ],
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn reports_the_next_songs_position_from_its_first_sample_heard() {
        let (a, b) = (fixture("gapless-a.flac"), fixture("gapless-b.flac"));
        let (player, fake) = engine(&[("speakers", CD)]);
        player.play(&a).unwrap();
        player.set_next(Some(&b)).unwrap();
        buffered(&player);

        // 10 ms before the join: still the first Song.
        fake.pull(GAPLESS_SPLIT - 441);
        let status = player.status();
        assert_eq!(status.path.as_deref(), Some(a.as_path()));
        assert_eq!(status.position_ms, 592);
        assert_eq!(status.duration_ms, Some(602));

        // Past the join: the next Song, from its start.
        fake.pull(441 + 4410);
        eventually("the player advances", || {
            player.status().path.as_deref() == Some(b.as_path())
        });
        let status = player.status();
        assert_eq!(status.state, PlayState::Playing);
        assert_eq!(status.position_ms, 100);
        assert_eq!(status.duration_ms, Some(397));
    }

    #[test]
    fn songs_at_different_rates_follow_without_a_gap() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.wav"), dir.path().join("b.wav"));
        write_wav(&a, 44_100, 2, 0.5);
        write_wav(&b, 48_000, 1, 0.5);
        let (player, fake) = engine(&[("speakers", DAT)]);
        let events = player.subscribe();
        player.play(&a).unwrap();
        player.set_next(Some(&b)).unwrap();

        let heard = play_steadily_to_the_end(&player, &fake);
        // Both halves of a second, at 48 kHz, and nothing more: the resampler's tail
        // comes out between them, not after a pause.
        let frames = tone_frames(&heard, 2, 0.5);
        assert!(
            (47_000..=48_100).contains(&frames),
            "{frames} frames of tone"
        );
        let left = left_channel(&heard);
        let join = 24_000;
        let longest_silence = left[join - 2000..join + 2000]
            .split(|s| s.abs() >= 1e-3)
            .map(<[f32]>::len)
            .max()
            .unwrap();
        assert!(longest_silence <= 2, "{longest_silence} silent frames");
        assert!(
            events
                .try_iter()
                .any(|e| matches!(e, PlayerEvent::Advanced { .. }))
        );
    }

    #[test]
    fn seeking_after_the_next_song_is_buffered_plays_both_from_there() {
        let (a, b) = (fixture("gapless-a.flac"), fixture("gapless-b.flac"));
        let (player, fake) = engine(&[("speakers", CD)]);
        let events = player.subscribe();
        player.play(&a).unwrap();
        player.set_next(Some(&b)).unwrap();
        buffered(&player); // the next Song is buffered behind the first by now

        player.seek(Duration::from_millis(500)).unwrap();
        let heard = play_steadily_to_the_end(&player, &fake);
        // The rest of the first Song, then all of the next, rejoining as before. Line
        // the audio up with the sine it was cut from: it starts 500 ms in, after
        // whatever silence the device played before the engine caught up with the
        // seek (the buffer was full of audio to discard). One shift has to fit both
        // sides of the join.
        let left = left_channel(&heard);
        let start = (0..2048)
            .min_by_key(|&s| {
                let error: f32 = (1000..2000)
                    .map(|i| (left[s + i] - gapless_sine(22_050 + i, 44_100)).abs())
                    .sum();
                (error * 1e6) as u64
            })
            .unwrap();
        let lined_up = [vec![0.0; 22_050], left[start..].to_vec()].concat();
        assert_rejoins("after a seek", &lined_up, 44_100, GAPLESS_SPLIT, 0.02);
        let expected = 44_100 - 22_050;
        // Less the fade-in after the seek.
        let frames = tone_frames(&heard, 2, 0.125);
        assert!(frames.abs_diff(expected) < 400, "{frames} frames of tone");
        assert!(events.try_iter().any(|e| e
            == PlayerEvent::Advanced {
                from: a.clone(),
                path: b.clone()
            }));
    }

    #[test]
    fn the_next_song_can_be_replaced_or_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, c) = (
            dir.path().join("a.wav"),
            dir.path().join("b.wav"),
            dir.path().join("c.wav"),
        );
        for path in [&a, &b, &c] {
            write_wav(path, 44_100, 2, 0.3);
        }
        let (player, fake) = engine(&[("speakers", CD)]);
        let events = player.subscribe();
        player.play(&a).unwrap();
        player.set_next(Some(&b)).unwrap();
        buffered(&player); // b is buffered behind a by now
        player.set_next(Some(&c)).unwrap();
        play_steadily_to_the_end(&player, &fake);
        let events: Vec<_> = events.try_iter().collect();
        assert_eq!(
            events[1..],
            [
                PlayerEvent::Advanced {
                    from: a.clone(),
                    path: c.clone()
                },
                PlayerEvent::Ended { path: c.clone() }
            ]
        );

        let events = player.subscribe();
        player.play(&a).unwrap();
        player.set_next(Some(&b)).unwrap();
        buffered(&player);
        player.set_next(None).unwrap();
        play_steadily_to_the_end(&player, &fake);
        let events: Vec<_> = events.try_iter().collect();
        assert_eq!(events[1..], [PlayerEvent::Ended { path: a.clone() }]);
    }

    #[test]
    fn set_next_rejects_an_unplayable_song_and_does_nothing_when_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let good = tone(dir.path(), 1.0);
        let bad = dir.path().join("bad.mp3");
        std::fs::write(&bad, b"not audio").unwrap();
        let (player, _fake) = engine(&[("speakers", CD)]);

        player.set_next(Some(&good)).unwrap();
        assert_eq!(player.status().state, PlayState::Stopped);

        player.play(&good).unwrap();
        assert!(matches!(
            player.set_next(Some(&bad)),
            Err(PlayerError::Unsupported(_))
        ));
        assert_eq!(player.status().state, PlayState::Playing);
    }

    #[test]
    fn play_forgets_the_next_song() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.wav"), dir.path().join("b.wav"));
        write_wav(&a, 44_100, 2, 0.2);
        write_wav(&b, 44_100, 2, 0.2);
        let (player, fake) = engine(&[("speakers", CD)]);
        player.play(&a).unwrap();
        player.set_next(Some(&b)).unwrap();
        player.play(&a).unwrap();
        let events = player.subscribe();
        play_steadily_to_the_end(&player, &fake);
        assert_eq!(
            events.try_iter().collect::<Vec<_>>(),
            [PlayerEvent::Ended { path: a }]
        );
    }

    #[test]
    fn playing_another_song_reuses_the_output() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone(dir.path(), 1.0);
        let (player, fake) = engine(&[("speakers", CD)]);
        player.play(&path).unwrap();
        player.play(&path).unwrap();
        assert_eq!(fake.opened(), 1);
    }
}
