//! Generated audio and the repo's own fixtures only.

use std::cell::Cell;
use std::f64::consts::TAU;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use tempfile::TempDir;

use super::cache::MAX_BYTES;
use super::*;
use crate::app_data::AppData;
use crate::audio_key::AudioKey;
use crate::playback::decode::Decoder;
use crate::playback::decode::tests::{FIXTURES, fixture};
use crate::scan::downloads_allowed_here;
use crate::tags::tests::{mp3_with_serato, tone};

const RATE: u32 = 44_100;

/// A 16-bit WAV of what `sample` gives for each time (in seconds) and channel.
fn wav(path: &Path, channels: u16, seconds: f64, sample: impl Fn(f64, u16) -> f64) {
    let frames = (f64::from(RATE) * seconds) as u32;
    let data = frames * u32::from(channels) * 2;
    wav_saying(path, channels, frames, data, sample);
}

/// [`wav`], with `data` as the length its header gives.
fn wav_saying(
    path: &Path,
    channels: u16,
    frames: u32,
    data: u32,
    sample: impl Fn(f64, u16) -> f64,
) {
    let mut out = Vec::new();
    out.extend(b"RIFF");
    out.extend(data.saturating_add(36).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(channels.to_le_bytes());
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * u32::from(channels) * 2).to_le_bytes());
    out.extend((channels * 2).to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    for i in 0..frames {
        for channel in 0..channels {
            let v = sample(f64::from(i) / f64::from(RATE), channel);
            out.extend(((v * 32767.0) as i16).to_le_bytes());
        }
    }
    std::fs::write(path, out).unwrap();
}

fn sine(hz: f64, amplitude: f64) -> impl Fn(f64, u16) -> f64 {
    move |t, _| amplitude * (TAU * hz * t).sin()
}

/// A folder with a cache in it, and room for files.
struct Fixture {
    dir: TempDir,
    cache: WaveformCache,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let cache = WaveformCache::new(&AppData::at(dir.path().join("app")));
        Self { dir, cache }
    }

    fn holding(max_songs: i64) -> Self {
        let mut f = Self::new();
        f.cache = WaveformCache::holding(&f.app(), max_songs);
        f
    }

    fn app(&self) -> AppData {
        AppData::at(self.dir.path().join("app"))
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn waveform(&self, path: &Path) -> Waveform {
        waveform(path, &self.cache, &|| true).unwrap()
    }

    /// Whether the waveform comes from the cache: an analysis asks more than once
    /// whether it is still wanted.
    fn is_kept(&self, path: &Path) -> bool {
        let asked = Cell::new(0);
        let wanted = || {
            asked.set(asked.get() + 1);
            asked.get() == 1
        };
        match waveform(path, &self.cache, &wanted) {
            Ok(_) => true,
            Err(WaveformError::Dropped) => false,
            Err(e) => panic!("{e}"),
        }
    }
}

/// A point's peak, low, mid and high, as levels from 0 to 1.
fn point(w: &Waveform, i: usize) -> [f64; 4] {
    let bytes = &w.as_bytes()[i * POINT_BYTES..][..POINT_BYTES];
    std::array::from_fn(|k| (f64::from(bytes[k]) / 255.0).powi(2))
}

fn is_silent(w: &Waveform, points: std::ops::Range<usize>) -> bool {
    w.as_bytes()[points.start * POINT_BYTES..points.end * POINT_BYTES]
        .iter()
        .all(|&b| b == 0)
}

fn contents(path: &Path) -> (Vec<u8>, std::time::SystemTime) {
    let modified = std::fs::metadata(path).unwrap().modified().unwrap();
    (std::fs::read(path).unwrap(), modified)
}

fn key(n: u32) -> AudioKey {
    let mut bytes = [0; 16];
    // Spread like real hashes, so the index fills the way it will.
    bytes[..4].copy_from_slice(&n.wrapping_mul(2_654_435_761).to_be_bytes());
    bytes[4..8].copy_from_slice(&n.to_be_bytes());
    AudioKey::from_bytes(bytes)
}

fn made_up(n: u32) -> Waveform {
    Waveform::from_bytes((0..Waveform::BYTES).map(|i| (i as u32 + n) as u8).collect()).unwrap()
}

// ---- Analysing ----

#[test]
fn tones_land_in_their_bands() {
    let f = Fixture::new();
    for (hz, band) in [(60.0, 1), (600.0, 2), (8_000.0, 3)] {
        let path = f.path("tone.wav");
        wav(&path, 2, 3.0, sine(hz, 0.5));
        let p = point(&f.waveform(&path), POINTS / 2);
        assert!((p[0] - 0.5).abs() < 0.02, "{hz} Hz: {p:?}");
        // A sine's RMS is its peak over the root of 2.
        assert!((p[band] - 0.354).abs() < 0.03, "{hz} Hz: {p:?}");
        for other in (1..4).filter(|&b| b != band) {
            assert!(p[other] < p[band] / 5.0, "{hz} Hz: {p:?}");
        }
    }
}

#[test]
fn a_tone_opposite_in_two_channels_is_not_lost() {
    let f = Fixture::new();
    let path = f.path("opposite.wav");
    wav(&path, 2, 2.0, |t, channel| {
        let v = 0.5 * (TAU * 600.0 * t).sin();
        if channel == 0 { v } else { -v }
    });
    let p = point(&f.waveform(&path), POINTS / 2);
    assert!((p[0] - 0.5).abs() < 0.02, "{p:?}");
    assert!((p[2] - 0.354).abs() < 0.03, "{p:?}");
}

#[test]
fn levels_follow_the_song_from_start_to_end() {
    let f = Fixture::new();
    let path = f.path("steps.wav");
    // Low and loud, then silent, then high and quiet.
    wav(&path, 1, 30.0, |t, _| match t {
        t if t < 10.0 => 0.8 * (TAU * 60.0 * t).sin(),
        t if t < 20.0 => 0.0,
        t => 0.1 * (TAU * 8_000.0 * t).sin(),
    });
    let w = f.waveform(&path);
    let third = POINTS / 3;
    for i in [0, third / 2, third - 1] {
        let p = point(&w, i);
        assert!((p[0] - 0.8).abs() < 0.02 && p[1] > 0.5, "point {i}: {p:?}");
    }
    assert!(is_silent(&w, third + 5..2 * third - 1));
    for i in [2 * third + 1, POINTS - 1] {
        let p = point(&w, i);
        assert!((p[0] - 0.1).abs() < 0.01 && p[3] > 0.06, "point {i}: {p:?}");
    }
}

#[test]
fn very_short_songs_fill_every_point() {
    let f = Fixture::new();
    for seconds in [0.0001, 0.003, 0.05, 1.0] {
        let path = f.path("short.wav");
        wav(&path, 2, seconds, |_, _| 0.5);
        let w = f.waveform(&path);
        for i in 0..POINTS {
            let peak = point(&w, i)[0];
            assert!((peak - 0.5).abs() < 0.02, "{seconds} s, point {i}: {peak}");
        }
    }
}

#[test]
fn silence_is_a_full_set_of_empty_points() {
    let f = Fixture::new();
    let path = f.path("silence.wav");
    wav(&path, 2, 5.0, |_, _| 0.0);
    assert!(is_silent(&f.waveform(&path), 0..POINTS));
}

#[test]
fn a_song_whose_length_is_not_in_the_header_is_covered_whole() {
    let f = Fixture::new();
    // A FLAC whose header says 0 samples, which means "unknown".
    let path = f.path("unknown.flac");
    let mut bytes = std::fs::read(fixture("tone.flac")).unwrap();
    bytes[21] &= 0xf0;
    bytes[22..26].fill(0);
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(Decoder::open(&path).unwrap().duration(), None);
    let w = f.waveform(&path);
    for i in [POINTS / 4, POINTS / 2, POINTS - POINTS / 8] {
        let p = point(&w, i);
        assert!(p[2] > 0.03, "point {i}: {p:?}");
    }
}

#[test]
fn a_song_cut_short_is_silent_where_its_audio_is_missing() {
    let f = Fixture::new();
    let path = f.path("cut.wav");
    // The header promises twice what there is, and the player goes by the header.
    wav_saying(&path, 1, RATE * 2, RATE * 2 * 4, sine(600.0, 0.5));
    let says = Decoder::open(&path).unwrap().duration().unwrap();
    assert_eq!(says.as_secs(), 4);
    let w = f.waveform(&path);
    assert!(point(&w, POINTS / 2 - 5)[0] > 0.4);
    assert!(is_silent(&w, POINTS / 2 + 5..POINTS));
}

#[test]
fn every_format_is_analysed_and_no_file_is_modified() {
    let f = Fixture::new();
    for name in FIXTURES {
        let path = f.path(name);
        std::fs::copy(fixture(name), &path).unwrap();
        let before = contents(&path);
        let p = point(&f.waveform(&path), POINTS / 2);
        // 440 Hz.
        assert!(p[2] > 0.03 && p[2] > p[1] && p[2] > p[3], "{name}: {p:?}");
        assert!(contents(&path) == before, "{name} changed");
    }
}

#[test]
fn a_file_that_is_not_audio_fails() {
    let f = Fixture::new();
    let path = f.path("notes.mp3");
    std::fs::write(&path, b"not audio").unwrap();
    let result = waveform(&path, &f.cache, &|| true);
    assert!(matches!(result, Err(WaveformError::Unreadable(_))));
}

#[test]
fn an_analysis_stops_partway_and_keeps_nothing() {
    let f = Fixture::new();
    let path = f.path("long.wav");
    wav(&path, 2, 20.0, sine(600.0, 0.5));
    let asked = Cell::new(0);
    let result = waveform(&path, &f.cache, &|| {
        asked.set(asked.get() + 1);
        asked.get() < 5
    });
    assert!(matches!(result, Err(WaveformError::Dropped)));
    // It stopped at the first "no".
    assert_eq!(asked.get(), 5);
    assert!(!f.is_kept(&path));
}

// ---- Cloud-only files ----

#[test]
fn nothing_can_be_downloaded_while_analysing() {
    let f = Fixture::new();
    let path = f.path("tone.wav");
    wav(&path, 2, 1.0, sine(600.0, 0.5));
    let asked = Cell::new(0);
    waveform(&path, &f.cache, &|| {
        asked.set(asked.get() + 1);
        // Where the OS lets a thread forbid it (macOS), from before the audio key on.
        assert_eq!(downloads_allowed_here(), cfg!(not(target_os = "macos")));
        true
    })
    .unwrap();
    assert!(asked.get() > 2);
    assert!(downloads_allowed_here());
}

#[cfg(target_os = "macos")]
#[test]
fn a_refused_download_means_cloud_only() {
    let refused = std::io::Error::from_raw_os_error(libc::EDEADLK);
    assert!(matches!(from_io(refused), WaveformError::CloudOnly));
    let gone = std::io::Error::from(std::io::ErrorKind::NotFound);
    assert!(matches!(from_io(gone), WaveformError::Unreadable(_)));
}

// ---- The cache ----

#[test]
fn a_waveform_is_kept_and_found_again() {
    let f = Fixture::new();
    let path = f.path("tone.wav");
    wav(&path, 2, 1.0, sine(600.0, 0.5));
    assert!(!f.is_kept(&path));
    let analysed = f.waveform(&path);
    assert!(f.is_kept(&path));
    assert_eq!(f.waveform(&path), analysed);
}

#[test]
fn a_tag_edit_or_a_move_keeps_the_waveform() {
    let f = Fixture::new();
    let plain = tone("tone.mp3", f.dir.path(), "plain.mp3");
    let analysed = f.waveform(&plain);
    // The same audio with other Tags, under another name.
    let tagged = mp3_with_serato(f.dir.path(), "tagged.mp3");
    assert_ne!(
        std::fs::read(&plain).unwrap(),
        std::fs::read(&tagged).unwrap()
    );
    assert!(f.is_kept(&tagged));
    assert_eq!(f.waveform(&tagged), analysed);
}

#[test]
fn changed_audio_gets_a_new_waveform() {
    let f = Fixture::new();
    let path = f.path("song.wav");
    wav(&path, 2, 1.0, sine(60.0, 0.5));
    let old = f.waveform(&path);
    wav(&path, 2, 1.0, sine(8_000.0, 0.5));
    assert!(!f.is_kept(&path));
    assert_ne!(f.waveform(&path), old);
}

#[test]
fn a_waveform_from_another_version_counts_as_missing() {
    for column in ["analysis_version", "audio_key_version"] {
        let f = Fixture::new();
        f.cache.put(key(1), &made_up(1), 1);
        assert_eq!(f.cache.get(key(1), 2), Some(made_up(1)));
        rusqlite::Connection::open(f.cache.file())
            .unwrap()
            .execute(&format!("UPDATE waveform SET {column} = {column} - 1"), [])
            .unwrap();
        assert_eq!(f.cache.get(key(1), 3), None, "{column}");
        f.cache.put(key(1), &made_up(2), 4);
        assert_eq!(f.cache.get(key(1), 5), Some(made_up(2)), "{column}");
    }
}

#[test]
fn the_ones_played_longest_ago_go_first() {
    let f = Fixture::holding(3);
    for n in 1..=3 {
        f.cache.put(key(n), &made_up(n), i64::from(n));
    }
    // Played again, so 2 is now the oldest.
    assert!(f.cache.get(key(1), 4).is_some());
    f.cache.put(key(4), &made_up(4), 5);
    assert_eq!(f.cache.get(key(2), 6), None);
    for n in [1, 3, 4] {
        assert_eq!(f.cache.get(key(n), 7), Some(made_up(n)), "{n}");
    }
}

/// What the cache's folder takes, journal included.
fn on_disk(folder: &Path) -> u64 {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.metadata().ok())
        .map(|m| m.len())
        .sum()
}

#[test]
fn the_cache_stays_within_10_mb_on_disk() {
    let f = Fixture::new();
    let folder = f.cache.file().parent().unwrap().to_owned();
    let (most, full) = (AtomicU64::new(0), AtomicBool::new(false));
    std::thread::scope(|s| {
        // Looks while changes are being written too, for the journal.
        s.spawn(|| {
            while !full.load(Ordering::Relaxed) {
                most.fetch_max(on_disk(&folder), Ordering::Relaxed);
            }
        });
        // Past full, so waveforms are replaced as well as added.
        for n in 0..2_000 {
            f.cache.put(key(n), &made_up(n), i64::from(n));
        }
        full.store(true, Ordering::Relaxed);
    });
    let (most, after) = (most.into_inner(), on_disk(&folder));
    println!("full: {after} bytes, {most} at most while writing");
    assert!(most.max(after) <= MAX_BYTES, "{most} {after}");
    // And it holds about as many as the spec says.
    assert_eq!(f.cache.get(key(449), 3_000), None);
    assert_eq!(f.cache.get(key(450), 3_000), Some(made_up(450)));
}

#[test]
fn a_damaged_cache_is_started_again() {
    let f = Fixture::new();
    let damages: [&dyn Fn(&Path); 4] = [
        &|file| std::fs::write(file, b"this is not a database at all, not even close").unwrap(),
        // The header is whole, what follows isn't.
        &|file| {
            let mut bytes = std::fs::read(file).unwrap();
            bytes[100..].fill(0xa5);
            std::fs::write(file, bytes).unwrap();
        },
        &|file| {
            let db = rusqlite::Connection::open(file).unwrap();
            db.execute_batch("DROP TABLE waveform; CREATE TABLE waveform (other TEXT);")
                .unwrap();
        },
        &|file| std::fs::write(file, vec![0; MAX_BYTES as usize + 1]).unwrap(),
    ];
    for (i, damage) in damages.iter().enumerate() {
        f.cache.put(key(1), &made_up(1), 1);
        damage(&f.cache.file());
        assert_eq!(f.cache.get(key(1), 2), None, "damage {i}");
        f.cache.put(key(1), &made_up(1), 3);
        assert_eq!(f.cache.get(key(1), 4), Some(made_up(1)), "damage {i}");
    }
}

#[test]
fn the_cache_can_be_deleted_while_the_app_runs() {
    let f = Fixture::new();
    f.cache.put(key(1), &made_up(1), 1);
    std::fs::remove_dir_all(f.cache.file().parent().unwrap()).unwrap();
    assert_eq!(f.cache.get(key(1), 2), None);
    f.cache.put(key(1), &made_up(1), 3);
    assert_eq!(f.cache.get(key(1), 4), Some(made_up(1)));
}

#[test]
fn a_cache_that_cannot_be_written_only_costs_an_analysis() {
    let f = Fixture::new();
    // A file where its folder should be.
    std::fs::create_dir_all(f.app().dir()).unwrap();
    std::fs::write(f.app().dir().join("waveforms"), b"").unwrap();
    let path = f.path("tone.wav");
    wav(&path, 1, 0.5, sine(600.0, 0.5));
    f.waveform(&path);
}

#[test]
fn two_copies_of_the_app_share_the_cache() {
    let f = Fixture::holding(40);
    std::thread::scope(|s| {
        for copy in 0..2 {
            let app = f.app();
            s.spawn(move || {
                let cache = WaveformCache::holding(&app, 40);
                for n in 0..30 {
                    let n = copy * 20 + n;
                    cache.put(key(n), &made_up(n), i64::from(n));
                    assert_eq!(cache.get(key(n), i64::from(n)), Some(made_up(n)));
                }
            });
        }
    });
    let rows: i64 = rusqlite::Connection::open(f.cache.file())
        .unwrap()
        .query_row("SELECT count(*) FROM waveform", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 40);
}

/// How long a 4-minute Song takes:
/// `cargo test --release -p opentransorma-core waveform -- --ignored --nocapture`
#[test]
#[ignore = "a measurement, not a check"]
fn time_a_four_minute_song() {
    let f = Fixture::new();
    let wav_path = f.path("song.wav");
    wav(&wav_path, 2, 240.0, |t, channel| {
        let beat = (-(t * 2.0).fract() * 8.0).exp();
        0.5 * beat * (TAU * 55.0 * t).sin()
            + 0.2 * (TAU * 440.0 * t).sin()
            + 0.1 * (TAU * (6_000.0 + 500.0 * f64::from(channel)) * t).sin()
    });
    let mut times: Vec<_> = (0..7)
        .map(|_| {
            let start = std::time::Instant::now();
            analyse::analyse(&wav_path, &|| true).unwrap();
            start.elapsed()
        })
        .collect();
    times.sort();
    println!(
        "WAV: median {:?}, {:?} to {:?}",
        times[3], times[0], times[6]
    );
}
