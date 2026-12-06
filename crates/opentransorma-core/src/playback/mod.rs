//! Playback: the [`Player`] trait and [`AudioEngine`], our engine behind it.
//!
//! The engine plays one Song at a time, with the next one lined up for a gapless
//! change of Song (the Queue drives it from outside):
//!
//! ```text
//! file ─▶ decode (Symphonia + libopus) ─▶ convert (channels, band-limited resampling)
//!   ─▶ ring buffer ─▶ DSP slot (Song gain, EQ, limiter) ─▶ volume fader ─▶ output (cpal)
//! └──────────────── engine thread ─────────────┘ └──── device callback ────┘
//! ```
//!
//! Everything left of the ring buffer runs on the engine's own thread; everything right
//! of it runs in the device's real-time callback. Audio never plays through the
//! webview (docs/adr/0001-rust-core-tauri-react.md). libmpv can replace the engine
//! behind the same trait.

pub(crate) mod convert;
pub(crate) mod decode;
mod dsp;
mod engine;
mod gain;
mod gapless;
mod measure;
mod output;
mod settings;

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use serde::Serialize;

pub use dsp::{EQ_BAND_HZ, EQ_BANDS, EQ_MAX_DB, EqSettings};
pub use engine::AudioEngine;
pub use gain::{
    Gain, GainMode, Loudness, MAX_BOOST_DB, MAX_CUT_DB, REFERENCE_LUFS, read_replay_gain,
};
pub use measure::{MeasureError, Measurement, SILENCE_LUFS, measure_loudness};
pub use settings::AudioSettings;

/// Plays Songs. Implementations are cheap to share between threads.
pub trait Player: Send + Sync {
    /// Stops whatever is playing and plays `path` from the start. Returns once the file
    /// is open, so a Cloud-only Song waits here for its download.
    fn play(&self, path: &Path) -> Result<(), PlayerError>;

    /// Sets the Song to play straight after the current one, gaplessly: its first
    /// sample follows the current Song's last, and the player sends
    /// [`PlayerEvent::Advanced`] (not `Ended` and `Started`) when it is heard. It is
    /// then the current Song, so call this again with the one after it. `None` forgets
    /// it, and the current Song ends as usual. A later call replaces an earlier one;
    /// [`Player::play`] and [`Player::stop`] forget it.
    ///
    /// Opens the file before returning (a Cloud-only Song waits here for its download,
    /// without holding up playback), so an unplayable Song is an error here, not a gap
    /// later. Does nothing when stopped.
    ///
    /// Call it as soon as the current Song starts: the next Song's audio is buffered
    /// up to a second ahead, and changing it after that costs a brief fade at the
    /// current position.
    fn set_next(&self, path: Option<&Path>) -> Result<(), PlayerError>;

    /// Pauses, keeping the position. Does nothing when stopped.
    fn pause(&self);

    /// Resumes after a pause. Fails only if no output device can be opened.
    fn resume(&self) -> Result<(), PlayerError>;

    /// Stops and forgets the current Song.
    fn stop(&self);

    /// Moves to `position` in the current Song (clamped to its length). Does nothing
    /// when stopped.
    fn seek(&self, position: Duration) -> Result<(), PlayerError>;

    /// Sets the volume, from 0.0 (silent) to 1.0 (full), as a linear gain.
    fn set_volume(&self, volume: f32);

    /// What the player is doing now.
    fn status(&self) -> PlayerStatus;

    /// The output devices available now.
    fn output_devices(&self) -> Result<Vec<OutputDevice>, PlayerError>;

    /// Plays through the device with this id from [`Player::output_devices`], or through
    /// the system default when `None`. Takes effect immediately, mid-Song included.
    /// If the chosen device is unplugged later, playback moves to the system default.
    /// A device that fails to open, or takes more than a few seconds, is given up on:
    /// playback stays where it was and [`PlayerEvent::OutputFailed`] is sent.
    fn set_output_device(&self, id: Option<&str>) -> Result<(), PlayerError>;

    /// Events from now on, such as a Song ending.
    fn subscribe(&self) -> mpsc::Receiver<PlayerEvent>;

    /// Turns normalization on or off (on by default). Takes effect immediately, with a
    /// short ramp. Players without normalization ignore this.
    fn set_normalization(&self, _on: bool) {}

    /// Sets the EQ (flat by default). Takes effect immediately, gliding to the new
    /// gains. Players without an EQ ignore this.
    fn set_eq(&self, _eq: &EqSettings) {}

    /// Track or album gain, for Songs started from now on. The Queue chooses
    /// [`GainMode::Album`] when it was started from an Album and plays in album order.
    fn set_gain_mode(&self, _mode: GainMode) {}

    /// The loudness of the Song at `path` from the Library Database (its EBU R128
    /// measurement, see [`crate::loudness::song_loudness`]), used when that Song plays
    /// and its file has no ReplayGain tags. Call it before playing the Song.
    fn set_loudness(&self, _path: &Path, _loudness: Loudness) {}
}

/// Why the player couldn't do something.
#[derive(Debug, thiserror::Error)]
pub enum PlayerError {
    #[error("couldn't open the file: {0}")]
    Open(#[from] std::io::Error),
    #[error("unsupported audio: {0}")]
    Unsupported(String),
    #[error("couldn't decode the audio: {0}")]
    Decode(String),
    #[error("couldn't seek: {0}")]
    Seek(String),
    #[error("no audio output device")]
    NoOutputDevice,
    #[error("no output device with id {0}")]
    UnknownDevice(String),
    #[error("audio output failed: {0}")]
    Output(String),
    /// Opening the output device took too long; the string names the device.
    #[error("{0} didn't open in time")]
    OutputTimeout(String),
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
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerStatus {
    pub state: PlayState,
    /// The Song playing or paused.
    pub path: Option<PathBuf>,
    /// How far into the Song playback is, as heard (not as decoded).
    pub position_ms: u64,
    /// The Song's length, when its file says.
    pub duration_ms: Option<u64>,
    /// 0.0 to 1.0, linear.
    pub volume: f32,
    /// The chosen output device's id; `None` follows the system default.
    pub output_device: Option<String>,
}

/// An audio output device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputDevice {
    /// Stable across restarts; save it to remember the user's choice.
    pub id: String,
    /// For display.
    pub name: String,
    /// The system default output right now.
    pub is_default: bool,
}

/// Something that happened in the player, delivered to [`Player::subscribe`]rs.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PlayerEvent {
    /// A Song started playing.
    Started { path: PathBuf },
    /// A Song played to its end. The player is now stopped.
    Ended { path: PathBuf },
    /// `from` played to its end and the next Song ([`Player::set_next`]), `path`,
    /// carried straight on from it: `path` is now the current Song, its position
    /// counting from zero.
    Advanced { from: PathBuf, path: PathBuf },
    /// A Song couldn't be played to its end (for example, a damaged file). The player
    /// is now stopped.
    Failed { path: PathBuf, message: String },
    /// Playback moved to another output device: chosen by the user, rerouted by the OS,
    /// or the chosen device went away.
    OutputChanged { device: OutputDevice },
    /// No output device could be opened. The player is paused; resuming tries again.
    OutputLost { message: String },
    /// The output device chosen with [`Player::set_output_device`] couldn't be opened
    /// (it failed, or didn't open in time). Playback carries on where it was.
    OutputFailed {
        device: OutputDevice,
        message: String,
    },
}

/// Checks that the player can decode `path`: its container and codec are supported.
/// Reads only the file's headers. Used by scanning to find unimportable files.
pub(crate) fn check_decodable(path: &Path) -> Result<(), PlayerError> {
    decode::Decoder::open(path).map(drop)
}

/// What the player found in a file's headers, for files whose properties lofty can't
/// read (see `tags::lenient`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StreamInfo {
    /// `MP1`, `MP2` or `MP3` for MPEG audio; `None` for anything else.
    pub mpeg_layer: Option<&'static str>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u8>,
    pub duration: Option<Duration>,
}

/// [`check_decodable`], returning what the headers say.
pub(crate) fn stream_info(path: &Path) -> Result<StreamInfo, PlayerError> {
    decode::Decoder::open(path).map(|d| d.info())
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
    fn the_trait_can_be_used_as_an_object() {
        fn _takes(_: &dyn Player) {}
    }

    #[test]
    fn events_serialize_with_a_type_tag() {
        let event = PlayerEvent::Failed {
            path: "/a.flac".into(),
            message: "bad".into(),
        };
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            serde_json::json!({ "type": "failed", "path": "/a.flac", "message": "bad" })
        );
    }
}
