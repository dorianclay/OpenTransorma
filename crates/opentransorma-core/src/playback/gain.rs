//! Normalization: which gain a Song plays at (docs/spec/queue-and-playback.md,
//! "Playback").
//!
//! 1. The file's ReplayGain tags when present (Opus's `R128_*` tags count too).
//!    `iTunNORM` is ignored.
//! 2. Otherwise the EBU R128 measurement stored in the Library Database, which the
//!    caller passes in with [`super::Player::set_loudness`].
//! 3. Album gain when an Album plays in order ([`GainMode::Album`]), track gain
//!    otherwise; album gain falls back to track gain when a Song has none.
//!
//! Everything is relative to [`REFERENCE_LUFS`]. A Song with no loudness information
//! plays unchanged (0 dB).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use lofty::config::ParseOptions;
use lofty::file::TaggedFileExt;
use lofty::prelude::ItemKey;
use lofty::probe::Probe;
use serde::{Deserialize, Serialize};

/// The loudness every Song is brought to: -18 LUFS, ReplayGain 2.0's reference level.
/// Using it for EBU R128 measurements too means a ReplayGain-tagged Song and a measured
/// one end up equally loud. It leaves headroom for dynamic masters; the limiter
/// catches what a boost would push over.
pub const REFERENCE_LUFS: f32 = -18.0;
/// The most a Song is boosted, so near-silent recordings don't get their noise floor
/// raised to full volume.
pub const MAX_BOOST_DB: f32 = 12.0;
/// The most a Song is cut.
pub const MAX_CUT_DB: f32 = 24.0;
/// Opus `R128_*_GAIN` tags are relative to -23 LUFS; ReplayGain to -18.
const R128_TAG_OFFSET_DB: f32 = 5.0;
/// The gain for a Song whose loudness isn't known yet (no ReplayGain tags, not
/// measured yet). Modern masters sit around -9 to -12 LUFS, so playing them unchanged
/// would make them jump out well above measured Songs until the background
/// measurement reaches them; a typical cut keeps the difference small.
pub const UNKNOWN_GAIN_DB: f32 = -6.0;
/// How many Songs' loudness the player remembers.
const REMEMBERED: usize = 4096;

/// Track or album gain.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GainMode {
    /// Each Song at the reference loudness (shuffle, Playlists, mixed Queues).
    #[default]
    Track,
    /// The whole Album at the reference loudness, keeping its quiet and loud Songs as
    /// mastered. For a Queue started from an Album and playing in album order.
    Album,
}

/// A ReplayGain-style gain: how much to change a Song (or its Album) to reach
/// [`REFERENCE_LUFS`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Gain {
    pub gain_db: f32,
    /// The peak sample (or true peak), linear: 1.0 is full scale. Informational: the
    /// limiter, not a gain cap, prevents clipping, so loud and quiet Songs still match.
    pub peak: Option<f32>,
}

/// What is known about a Song's loudness.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Loudness {
    pub track: Option<Gain>,
    pub album: Option<Gain>,
}

impl Loudness {
    /// From an EBU R128 measurement: integrated loudness in LUFS and true peak in dBTP.
    pub fn from_measurement(loudness_lufs: f32, true_peak_dbtp: f32) -> Self {
        Self {
            track: Some(Gain {
                gain_db: REFERENCE_LUFS - loudness_lufs,
                peak: Some(10f32.powf(true_peak_dbtp / 20.0)),
            }),
            album: None,
        }
    }

    pub fn is_known(&self) -> bool {
        self.track.is_some() || self.album.is_some()
    }

    /// The gain to use in `mode`, in dB, before limits. Album gain falls back to track
    /// gain and the other way round.
    pub fn gain_db(&self, mode: GainMode) -> Option<f32> {
        let (first, second) = match mode {
            GainMode::Album => (self.album, self.track),
            GainMode::Track => (self.track, self.album),
        };
        first.or(second).map(|g| g.gain_db)
    }
}

/// The linear gain a Song with `loudness` plays at in `mode`, within
/// -[`MAX_CUT_DB`]..+[`MAX_BOOST_DB`]; [`UNKNOWN_GAIN_DB`] when nothing is known.
pub fn linear_gain(loudness: &Loudness, mode: GainMode) -> f32 {
    let db = loudness
        .gain_db(mode)
        .filter(|g| g.is_finite())
        .map_or(UNKNOWN_GAIN_DB, |g| g.clamp(-MAX_CUT_DB, MAX_BOOST_DB));
    10f32.powf(db / 20.0)
}

/// Reads a file's ReplayGain tags (`REPLAYGAIN_TRACK_GAIN` and friends, in any tag
/// format lofty knows, plus Opus `R128_TRACK_GAIN` / `R128_ALBUM_GAIN`). Never reads
/// `iTunNORM`. Returns `None` when the file has none or can't be read.
pub fn read_replay_gain(path: &Path) -> Option<Loudness> {
    let file = Probe::open(path)
        .ok()?
        .options(
            ParseOptions::new()
                .read_properties(false)
                .read_cover_art(false),
        )
        .read()
        .ok()?;
    let text = |key: ItemKey| {
        file.tags()
            .iter()
            .find_map(|t| t.get_string(key).map(str::to_owned))
    };
    let gain = |gain_key, peak_key, r128_key| {
        let peak = text(peak_key).and_then(|p| parse_number(&p));
        text(gain_key)
            .and_then(|g| parse_number(&g))
            .or_else(|| {
                // Q7.8 fixed point, relative to -23 LUFS.
                let q: i32 = text(r128_key)?.trim().parse().ok()?;
                Some(q as f32 / 256.0 + R128_TAG_OFFSET_DB)
            })
            .map(|gain_db| Gain { gain_db, peak })
    };
    let loudness = Loudness {
        track: gain(
            ItemKey::ReplayGainTrackGain,
            ItemKey::ReplayGainTrackPeak,
            ItemKey::R128TrackGain,
        ),
        album: gain(
            ItemKey::ReplayGainAlbumGain,
            ItemKey::ReplayGainAlbumPeak,
            ItemKey::R128AlbumGain,
        ),
    };
    loudness.is_known().then_some(loudness)
}

/// Parses "-6.48 dB", "+1.2dB", "0.988" and the like.
fn parse_number(text: &str) -> Option<f32> {
    let text = text.trim();
    let number = text
        .strip_suffix("dB")
        .or_else(|| text.strip_suffix("db"))
        .or_else(|| text.strip_suffix("DB"))
        .unwrap_or(text)
        .trim();
    number.parse::<f32>().ok().filter(|n| n.is_finite())
}

/// Per-Song loudness passed in by the Queue, and the gain mode it chose.
#[derive(Debug, Default)]
pub(crate) struct LoudnessBook {
    pub mode: GainMode,
    songs: HashMap<PathBuf, Loudness>,
}

impl LoudnessBook {
    pub fn remember(&mut self, path: &Path, loudness: Loudness) {
        if self.songs.len() >= REMEMBERED && !self.songs.contains_key(path) {
            // Forget an arbitrary entry; the Queue sets loudness just before playing.
            if let Some(key) = self.songs.keys().next().cloned() {
                self.songs.remove(&key);
            }
        }
        self.songs.insert(path.to_owned(), loudness);
    }

    pub fn get(&self, path: &Path) -> Option<Loudness> {
        self.songs.get(path).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lofty::config::WriteOptions;
    use lofty::prelude::{Accessor, TagExt};
    use lofty::tag::{Tag, TagType};

    fn db_to_linear(db: f32) -> f32 {
        10f32.powf(db / 20.0)
    }

    #[test]
    fn parses_replaygain_values() {
        assert_eq!(parse_number("-6.48 dB"), Some(-6.48));
        assert_eq!(parse_number("+1.20dB"), Some(1.2));
        assert_eq!(parse_number(" 0.988155 "), Some(0.988155));
        assert_eq!(parse_number("loud"), None);
        assert_eq!(parse_number("NaN dB"), None);
    }

    #[test]
    fn album_mode_prefers_album_gain_and_falls_back_to_track_gain() {
        let both = Loudness {
            track: Some(Gain {
                gain_db: -3.0,
                peak: None,
            }),
            album: Some(Gain {
                gain_db: -5.0,
                peak: None,
            }),
        };
        assert_eq!(both.gain_db(GainMode::Album), Some(-5.0));
        assert_eq!(both.gain_db(GainMode::Track), Some(-3.0));
        let track_only = Loudness {
            album: None,
            ..both
        };
        assert_eq!(track_only.gain_db(GainMode::Album), Some(-3.0));
        assert_eq!(Loudness::default().gain_db(GainMode::Track), None);
    }

    #[test]
    fn gains_are_limited_and_unknown_is_a_typical_cut() {
        assert!(
            (linear_gain(&Loudness::default(), GainMode::Track) - db_to_linear(UNKNOWN_GAIN_DB))
                .abs()
                < 1e-5
        );
        let quiet = Loudness::from_measurement(-60.0, -40.0);
        assert!((linear_gain(&quiet, GainMode::Track) - db_to_linear(MAX_BOOST_DB)).abs() < 1e-5);
        let loud = Loudness::from_measurement(-6.0, 0.0);
        assert!((linear_gain(&loud, GainMode::Track) - db_to_linear(-12.0)).abs() < 1e-5);
    }

    fn tagged_flac(dir: &Path, items: &[(ItemKey, &str)]) -> PathBuf {
        let path = dir.join("tagged.flac");
        std::fs::copy(crate::playback::decode::tests::fixture("tone.flac"), &path).unwrap();
        let mut tag = Tag::new(TagType::VorbisComments);
        tag.set_title("Tone".into());
        for (key, value) in items {
            assert!(tag.insert_text(*key, (*value).to_owned()));
        }
        tag.save_to_path(&path, WriteOptions::default()).unwrap();
        path
    }

    #[test]
    fn reads_replaygain_tags() {
        let dir = tempfile::tempdir().unwrap();
        let path = tagged_flac(
            dir.path(),
            &[
                (ItemKey::ReplayGainTrackGain, "-7.25 dB"),
                (ItemKey::ReplayGainTrackPeak, "0.98"),
                (ItemKey::ReplayGainAlbumGain, "-6.00 dB"),
            ],
        );
        let loudness = read_replay_gain(&path).unwrap();
        assert_eq!(
            loudness.track,
            Some(Gain {
                gain_db: -7.25,
                peak: Some(0.98)
            })
        );
        assert_eq!(loudness.gain_db(GainMode::Album), Some(-6.0));
    }

    #[test]
    fn reads_opus_r128_gain_tags() {
        let dir = tempfile::tempdir().unwrap();
        // -512/256 = -2 dB relative to -23 LUFS, so +3 dB relative to -18.
        let path = tagged_flac(dir.path(), &[(ItemKey::R128TrackGain, "-512")]);
        let loudness = read_replay_gain(&path).unwrap();
        assert_eq!(loudness.gain_db(GainMode::Track), Some(3.0));
    }

    #[test]
    fn a_file_without_replaygain_has_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = tagged_flac(dir.path(), &[]);
        assert_eq!(read_replay_gain(&path), None);
        assert_eq!(read_replay_gain(&dir.path().join("missing.flac")), None);
    }

    /// The peak of what the player plays over about `ms` of wall time, skipping the
    /// first 50 ms (fade-in and the limiter's delay).
    fn peak_played(fake: &crate::playback::output::fake::FakeBackend, ms: u64) -> f32 {
        let mut heard = Vec::new();
        for _ in 0..ms {
            heard.extend(fake.pull(256));
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        heard.iter().skip(4800).fold(0f32, |m, s| m.max(s.abs()))
    }

    #[test]
    fn the_engine_plays_each_song_at_its_gain() {
        use crate::playback::decode::Format;
        use crate::playback::output::fake::FakeBackend;
        use crate::playback::{AudioEngine, Player};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tone.wav");
        // A half-scale sine.
        crate::playback::test_support::write_wav(&path, 48_000, 2, 5.0);
        let fake = FakeBackend::new(&[(
            "a",
            Format {
                rate: 48_000,
                channels: 2,
            },
        )]);
        let player = AudioEngine::with_backend(Box::new(fake.clone()));
        let gain = |gain_db| {
            Some(Gain {
                gain_db,
                peak: None,
            })
        };
        player.set_loudness(
            &path,
            Loudness {
                track: gain(-6.0206),
                album: gain(-12.0412),
            },
        );

        player.play(&path).unwrap();
        let peak = peak_played(&fake, 150);
        assert!((peak - 0.25).abs() < 0.01, "track gain: {peak}");

        player.set_normalization(false);
        let peak = peak_played(&fake, 150);
        assert!((peak - 0.5).abs() < 0.01, "normalization off: {peak}");

        player.set_normalization(true);
        player.set_gain_mode(GainMode::Album);
        player.play(&path).unwrap();
        let peak = peak_played(&fake, 150);
        assert!((peak - 0.125).abs() < 0.01, "album gain: {peak}");
    }

    #[test]
    fn the_book_forgets_old_entries_beyond_its_size() {
        let mut book = LoudnessBook::default();
        for i in 0..REMEMBERED + 10 {
            book.remember(Path::new(&format!("/{i}.flac")), Loudness::default());
        }
        assert_eq!(book.songs.len(), REMEMBERED);
    }
}
