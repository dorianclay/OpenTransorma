//! Tracer-bullet playback: Symphonia decodes on an engine thread, cpal plays on the
//! default output device, and a lock-free ring buffer sits between them.
//!
//! Throwaway-grade. The real player (docs/spec/queue-and-playback.md) replaces this
//! behind a `Player` trait, with gapless playback and a queue.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use serde::Serialize;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Why playback couldn't start.
#[derive(Debug, thiserror::Error)]
pub enum PlayError {
    #[error("couldn't open the file: {0}")]
    Open(#[from] std::io::Error),
    #[error("unsupported audio: {0}")]
    Unsupported(String),
    #[error("no audio output device")]
    NoOutputDevice,
    #[error("audio output failed: {0}")]
    Output(String),
    #[error("the playback engine stopped")]
    EngineGone,
}

/// What the player is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PlayState {
    Stopped,
    Playing,
    Paused,
}

/// A snapshot of the player.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerStatus {
    pub state: PlayState,
    pub path: Option<PathBuf>,
}

enum Command {
    Play(PathBuf, mpsc::Sender<Result<(), PlayError>>),
    Pause,
    Resume,
}

/// Plays one file at a time on the default output device.
///
/// Cheap to share: every method sends a message to the engine thread.
pub struct Player {
    commands: mpsc::Sender<Command>,
    status: Arc<Mutex<PlayerStatus>>,
}

impl Player {
    /// Starts the engine thread. No audio device is opened until something plays.
    pub fn new() -> Self {
        let (commands, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(PlayerStatus {
            state: PlayState::Stopped,
            path: None,
        }));
        let engine_status = Arc::clone(&status);
        thread::Builder::new()
            .name("playback".into())
            .spawn(move || run_engine(rx, engine_status))
            .expect("failed to spawn the playback thread");
        Self { commands, status }
    }

    /// Stops whatever is playing and plays `path` from the start.
    pub fn play(&self, path: &Path) -> Result<(), PlayError> {
        let (reply, result) = mpsc::channel();
        self.commands
            .send(Command::Play(path.to_owned(), reply))
            .map_err(|_| PlayError::EngineGone)?;
        result.recv().map_err(|_| PlayError::EngineGone)?
    }

    pub fn pause(&self) {
        let _ = self.commands.send(Command::Pause);
    }

    pub fn resume(&self) {
        let _ = self.commands.send(Command::Resume);
    }

    pub fn status(&self) -> PlayerStatus {
        self.status.lock().unwrap().clone()
    }
}

impl Default for Player {
    fn default() -> Self {
        Self::new()
    }
}

fn run_engine(rx: mpsc::Receiver<Command>, status: Arc<Mutex<PlayerStatus>>) {
    let set_status = |state, path: Option<PathBuf>| {
        *status.lock().unwrap() = PlayerStatus { state, path };
    };
    let mut session: Option<Session> = None;
    loop {
        // While there is audio left to decode, poll for commands between packets;
        // once decoding is done, wait for a command or for the buffer to drain.
        let command = match &session {
            Some(s) if !s.source_done => match rx.try_recv() {
                Ok(c) => Some(c),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            },
            Some(_) => match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => return,
            },
        };

        match command {
            Some(Command::Play(path, reply)) => {
                session = None; // Drops the old stream, which stops it.
                match Session::start(&path) {
                    Ok(s) => {
                        session = Some(s);
                        set_status(PlayState::Playing, Some(path));
                        let _ = reply.send(Ok(()));
                    }
                    Err(e) => {
                        set_status(PlayState::Stopped, None);
                        let _ = reply.send(Err(e));
                    }
                }
            }
            Some(Command::Pause) => {
                if let Some(s) = &session {
                    s.paused.store(true, Ordering::Relaxed);
                    let path = status.lock().unwrap().path.clone();
                    set_status(PlayState::Paused, path);
                }
            }
            Some(Command::Resume) => {
                if let Some(s) = &session {
                    s.paused.store(false, Ordering::Relaxed);
                    let path = status.lock().unwrap().path.clone();
                    set_status(PlayState::Playing, path);
                }
            }
            None => {
                let Some(s) = session.as_mut() else { continue };
                if s.source_done {
                    if s.drained() {
                        session = None;
                        set_status(PlayState::Stopped, None);
                    }
                } else if !s.pump() {
                    // The ring buffer is full: let the device catch up.
                    thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }
}

/// One file playing on one output stream.
struct Session {
    _stream: cpal::Stream,
    paused: Arc<AtomicBool>,
    producer: rtrb::Producer<f32>,
    capacity: usize,
    source: Source,
    source_done: bool,
    out_channels: usize,
    out_rate: u32,
    pending: Vec<f32>,
    pending_pos: usize,
}

impl Session {
    fn start(path: &Path) -> Result<Self, PlayError> {
        let source = Source::open(path)?;

        let device = cpal::default_host()
            .default_output_device()
            .ok_or(PlayError::NoOutputDevice)?;
        let config = device
            .default_output_config()
            .map_err(|e| PlayError::Output(e.to_string()))?;
        let out_channels = usize::from(config.channels());
        let out_rate = config.sample_rate();

        // Half a second of audio between the decoder and the device.
        let capacity = out_rate as usize / 2 * out_channels;
        let (producer, consumer) = rtrb::RingBuffer::new(capacity);
        let paused = Arc::new(AtomicBool::new(false));

        let stream = match config.sample_format() {
            SampleFormat::F32 => build_stream::<f32>(&device, &config, consumer, &paused),
            SampleFormat::I16 => build_stream::<i16>(&device, &config, consumer, &paused),
            SampleFormat::I32 => build_stream::<i32>(&device, &config, consumer, &paused),
            SampleFormat::U16 => build_stream::<u16>(&device, &config, consumer, &paused),
            other => Err(PlayError::Output(format!(
                "unsupported sample format {other}"
            ))),
        }?;
        stream
            .play()
            .map_err(|e| PlayError::Output(e.to_string()))?;

        Ok(Self {
            _stream: stream,
            paused,
            producer,
            capacity,
            source,
            source_done: false,
            out_channels,
            out_rate,
            pending: Vec::new(),
            pending_pos: 0,
        })
    }

    /// Moves decoded audio towards the device. Returns false if the buffer is full.
    fn pump(&mut self) -> bool {
        if self.pending_pos < self.pending.len() {
            let free = self.producer.slots() / self.out_channels * self.out_channels;
            let n = free.min(self.pending.len() - self.pending_pos);
            if n == 0 {
                return false;
            }
            if let Ok(chunk) = self.producer.write_chunk_uninit(n) {
                let end = self.pending_pos + n;
                chunk.fill_from_iter(self.pending[self.pending_pos..end].iter().copied());
                self.pending_pos = end;
            }
            return true;
        }
        self.pending.clear();
        self.pending_pos = 0;
        if !self
            .source
            .next_chunk(self.out_channels, self.out_rate, &mut self.pending)
        {
            self.source_done = true;
        }
        true
    }

    fn drained(&self) -> bool {
        self.pending_pos >= self.pending.len() && self.producer.slots() == self.capacity
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    mut consumer: rtrb::Consumer<f32>,
    paused: &Arc<AtomicBool>,
) -> Result<cpal::Stream, PlayError>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels());
    let paused = Arc::clone(paused);
    device
        .build_output_stream(
            config.config(),
            move |data: &mut [T], _| {
                for frame in data.chunks_mut(channels) {
                    // Whole frames only, so channels never shift on an underrun.
                    let play = !paused.load(Ordering::Relaxed) && consumer.slots() >= channels;
                    for sample in frame {
                        let value = if play {
                            consumer.pop().unwrap_or(0.0)
                        } else {
                            0.0
                        };
                        *sample = T::from_sample(value);
                    }
                }
            },
            |err| log::error!("audio output error: {err}"),
            None,
        )
        .map_err(|e| PlayError::Output(e.to_string()))
}

/// A decoded audio file, converted on the fly to the output's channels and rate.
struct Source {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    scratch: Vec<f32>,
    remapped: Vec<f32>,
    resampler: Option<LinearResampler>,
}

impl Source {
    fn open(path: &Path) -> Result<Self, PlayError> {
        let file = std::fs::File::open(path)?;
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let format = symphonia::default::get_probe()
            .probe(
                &hint,
                stream,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|e| PlayError::Unsupported(e.to_string()))?;
        let track = format
            .default_track(TrackType::Audio)
            .ok_or_else(|| PlayError::Unsupported("no audio track".into()))?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or_else(|| PlayError::Unsupported("no audio codec parameters".into()))?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(|e| PlayError::Unsupported(e.to_string()))?;
        let track_id = track.id;
        Ok(Self {
            format,
            decoder,
            track_id,
            scratch: Vec::new(),
            remapped: Vec::new(),
            resampler: None,
        })
    }

    /// Decodes the next packet into `out` as interleaved samples at the output's
    /// channel count and rate. Returns false at the end of the file.
    fn next_chunk(&mut self, out_channels: usize, out_rate: u32, out: &mut Vec<f32>) -> bool {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => return false,
                Err(e) => {
                    log::warn!("stopping playback: {e}");
                    return false;
                }
            };
            if packet.track_id != self.track_id {
                continue;
            }
            let buffer = match self.decoder.decode(&packet) {
                Ok(b) => b,
                // A corrupt packet is skipped rather than ending the song.
                Err(SymphoniaError::DecodeError(_) | SymphoniaError::IoError(_)) => continue,
                Err(e) => {
                    log::warn!("stopping playback: {e}");
                    return false;
                }
            };
            let in_channels = buffer.spec().channels().count().max(1);
            let in_rate = buffer.spec().rate();
            self.scratch.resize(buffer.samples_interleaved(), 0.0);
            buffer.copy_to_slice_interleaved(&mut self.scratch);

            remap_channels(&self.scratch, in_channels, out_channels, &mut self.remapped);
            if in_rate == out_rate {
                out.extend_from_slice(&self.remapped);
            } else {
                let resampler = self
                    .resampler
                    .get_or_insert_with(|| LinearResampler::new(in_rate, out_rate, out_channels));
                resampler.process(&self.remapped, out);
            }
            return true;
        }
    }
}

/// Maps interleaved frames from `in_ch` to `out_ch` channels: mono fans out to every
/// channel; otherwise each output channel takes the matching input channel, and extra
/// output channels repeat the last input channel.
fn remap_channels(input: &[f32], in_ch: usize, out_ch: usize, out: &mut Vec<f32>) {
    out.clear();
    if in_ch == out_ch {
        out.extend_from_slice(input);
        return;
    }
    for frame in input.chunks_exact(in_ch) {
        out.extend((0..out_ch).map(|c| frame[c.min(in_ch - 1)]));
    }
}

/// Streaming linear-interpolation resampler. Good enough for a tracer bullet; the
/// real player needs a proper band-limited resampler.
struct LinearResampler {
    step: f64,
    channels: usize,
    /// Position of the next output frame, in input frames, relative to `last`.
    pos: f64,
    last: Option<Vec<f32>>,
    joined: Vec<f32>,
}

impl LinearResampler {
    fn new(in_rate: u32, out_rate: u32, channels: usize) -> Self {
        Self {
            step: f64::from(in_rate) / f64::from(out_rate),
            channels,
            pos: 0.0,
            last: None,
            joined: Vec::new(),
        }
    }

    fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let ch = self.channels;
        self.joined.clear();
        if let Some(last) = &self.last {
            self.joined.extend_from_slice(last);
        }
        self.joined.extend_from_slice(input);
        let frames = self.joined.len() / ch;
        if frames < 2 {
            return;
        }
        while (self.pos as usize) + 1 < frames {
            let i = self.pos as usize;
            let t = (self.pos - i as f64) as f32;
            let (a, b) = (
                &self.joined[i * ch..][..ch],
                &self.joined[(i + 1) * ch..][..ch],
            );
            out.extend(a.iter().zip(b).map(|(a, b)| a + (b - a) * t));
            self.pos += self.step;
        }
        self.pos -= (frames - 1) as f64;
        self.last = Some(self.joined[(frames - 1) * ch..].to_vec());
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::io::Write;
    use std::path::Path;

    /// Writes a 16-bit PCM WAV of a 440 Hz sine.
    pub fn write_wav(path: &Path, rate: u32, channels: u16, seconds: f32) {
        let frames = (rate as f32 * seconds) as u32;
        let data_len = frames * u32::from(channels) * 2;
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(b"RIFF").unwrap();
        f.write_all(&(36 + data_len).to_le_bytes()).unwrap();
        f.write_all(b"WAVEfmt ").unwrap();
        f.write_all(&16u32.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap();
        f.write_all(&channels.to_le_bytes()).unwrap();
        f.write_all(&rate.to_le_bytes()).unwrap();
        f.write_all(&(rate * u32::from(channels) * 2).to_le_bytes())
            .unwrap();
        f.write_all(&(channels * 2).to_le_bytes()).unwrap();
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&data_len.to_le_bytes()).unwrap();
        for i in 0..frames {
            let v = (i as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin();
            let s = (v * 0.5 * f32::from(i16::MAX)) as i16;
            for _ in 0..channels {
                f.write_all(&s.to_le_bytes()).unwrap();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_a_wav_to_the_output_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        test_support::write_wav(&path, 44_100, 1, 0.5);

        let mut source = Source::open(&path).unwrap();
        let mut out = Vec::new();
        while source.next_chunk(2, 48_000, &mut out) {}

        // 0.5 s at 48 kHz, stereo; the last interpolation step may drop a frame.
        let frames = out.len() / 2;
        assert!((23_990..=24_000).contains(&frames), "{frames} frames");
        assert!(out.as_chunks::<2>().0.iter().all(|[l, r]| l == r));
        assert!(out.iter().any(|s| s.abs() > 0.4));
    }

    #[test]
    fn rejects_a_file_that_is_not_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fake.mp3");
        std::fs::write(&path, b"definitely not audio").unwrap();
        assert!(matches!(
            Source::open(&path),
            Err(PlayError::Unsupported(_))
        ));
    }

    #[test]
    fn resampler_keeps_the_signal_continuous_across_chunks() {
        let ramp: Vec<f32> = (0..100).map(|i| i as f32).collect();
        let mut whole = Vec::new();
        LinearResampler::new(1, 2, 1).process(&ramp, &mut whole);

        let mut split = Vec::new();
        let mut r = LinearResampler::new(1, 2, 1);
        for chunk in ramp.chunks(7) {
            r.process(chunk, &mut split);
        }

        assert_eq!(whole, split);
        assert_eq!(whole[..5], [0.0, 0.5, 1.0, 1.5, 2.0]);
    }

    #[test]
    fn remaps_mono_to_stereo_and_surround_to_stereo() {
        let mut out = Vec::new();
        remap_channels(&[0.1, 0.2], 1, 2, &mut out);
        assert_eq!(out, [0.1, 0.1, 0.2, 0.2]);
        remap_channels(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 6, 2, &mut out);
        assert_eq!(out, [1.0, 2.0]);
    }
}
