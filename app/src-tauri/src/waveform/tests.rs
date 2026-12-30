//! The worker, with a made-up Queue and generated audio.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use tempfile::TempDir;
use uuid::Uuid;

use super::*;

/// Long enough for a slow machine; nothing waits this long when all is well.
const SOON: Duration = Duration::from_secs(30);
/// Long enough to be fairly sure that nothing more comes.
const A_WHILE: Duration = Duration::from_millis(200);

/// Songs' files, and which of them the worker asked about.
#[derive(Default)]
struct Files {
    songs: Mutex<HashMap<SongId, Availability>>,
    asked: Mutex<Vec<SongId>>,
}

impl SongFiles for Files {
    fn availability(&self, song: SongId) -> Availability {
        self.asked.lock().unwrap().push(song);
        let songs = self.songs.lock().unwrap();
        songs.get(&song).cloned().unwrap_or(Availability::Missing)
    }

    fn start_fetch(&self, _: SongId) {
        panic!("a waveform must never start a download");
    }
}

struct Fixture {
    dir: TempDir,
    files: Arc<Files>,
    queue: Arc<Mutex<Vec<SongId>>>,
    waveforms: Arc<Waveforms>,
    ready: Receiver<SongId>,
}

fn data(dir: &TempDir) -> AppData {
    AppData::at(dir.path().join("app"))
}

impl Fixture {
    fn new(on: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let settings = WaveformSettings {
            on,
            ..Default::default()
        };
        data(&dir).set_device_setting(KEY, &settings).unwrap();
        let files = Arc::new(Files::default());
        let queue: Arc<Mutex<Vec<SongId>>> = Arc::default();
        let (tx, ready) = mpsc::channel();
        let q = Arc::clone(&queue);
        let waveforms = Waveforms::start(
            data(&dir),
            Box::new(move || q.lock().unwrap().clone()),
            files.clone(),
            Box::new(move |song| {
                let _ = tx.send(song);
            }),
        )
        .unwrap();
        Self {
            dir,
            files,
            queue,
            waveforms,
            ready,
        }
    }

    fn set(&self, song: SongId, availability: Availability) {
        self.files.songs.lock().unwrap().insert(song, availability);
    }

    /// A Song of this many seconds, its file on this device.
    fn song(&self, seconds: u32) -> SongId {
        let song = SongId(Uuid::new_v4());
        self.set(song, Availability::Local(self.tone(seconds)));
        song
    }

    fn tone(&self, seconds: u32) -> PathBuf {
        let path = self.dir.path().join(format!("{}.wav", Uuid::new_v4()));
        write_tone(&path, seconds);
        path
    }

    fn queue(&self, songs: &[SongId]) {
        *self.queue.lock().unwrap() = songs.to_vec();
        self.waveforms.look_again();
    }

    fn turn(&self, on: bool) {
        let settings = WaveformSettings {
            on,
            ..Default::default()
        };
        self.waveforms.save(settings).unwrap();
    }

    fn next_ready(&self) -> SongId {
        self.ready.recv_timeout(SOON).expect("a waveform")
    }

    fn nothing_more(&self) {
        let more = self.ready.recv_timeout(A_WHILE);
        assert_eq!(more, Err(RecvTimeoutError::Timeout));
    }

    /// Whether the cache has the Song's waveform, so its analysis was finished. (A new
    /// one asks more than once whether it is still wanted.)
    fn is_kept(&self, song: SongId) -> bool {
        let Availability::Local(path) = self.files.availability(song) else {
            unreachable!()
        };
        let asked = std::cell::Cell::new(false);
        let cache = WaveformCache::new(&data(&self.dir));
        core::waveform(&path, &cache, &|| !asked.replace(true)).is_ok()
    }

    /// Waits until the worker has started on `song`.
    fn started(&self, song: SongId) {
        while !self.files.asked.lock().unwrap().contains(&song) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// A 16-bit mono WAV, different each time (so each has an audio key of its own).
fn write_tone(path: &Path, seconds: u32) {
    let rate = 44_100u32;
    let data = rate * seconds * 2;
    let step = 0.05 + f64::from(Uuid::new_v4().as_bytes()[0]) / 5_000.0;
    let mut out = Vec::new();
    out.extend(b"RIFF");
    out.extend((36 + data).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1, 0, 1, 0]);
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend([2, 0, 16, 0]);
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    for i in 0..rate * seconds {
        let v = (f64::from(i) * step).sin() * 16_000.0;
        out.extend((v as i16).to_le_bytes());
    }
    std::fs::write(path, out).unwrap();
}

#[test]
fn off_analyses_nothing_and_turning_on_starts_with_the_playing_song() {
    let f = Fixture::new(false);
    let (playing, next) = (f.song(1), f.song(1));
    f.queue(&[playing, next]);
    f.nothing_more();
    assert!(f.files.asked.lock().unwrap().is_empty());
    assert!(!f.dir.path().join("app/waveforms").exists());

    f.turn(true);
    assert_eq!([f.next_ready(), f.next_ready()], [playing, next]);
    let bytes = f.waveforms.ready(playing).unwrap();
    assert_eq!(bytes.len(), Waveform::BYTES);
    f.nothing_more();
}

#[test]
fn only_the_playing_song_and_the_next_have_a_waveform() {
    let f = Fixture::new(true);
    let songs = [f.song(1), f.song(1), f.song(1)];
    f.queue(&songs[..2]);
    f.next_ready();
    f.next_ready();
    f.queue(&songs[1..]);
    // The one that was next isn't analysed again.
    assert_eq!(f.next_ready(), songs[2]);
    assert!(f.waveforms.ready(songs[0]).is_none());
    assert!(f.waveforms.ready(songs[1]).is_some());
    f.nothing_more();
}

#[test]
fn a_skipped_songs_analysis_is_dropped_partway() {
    let f = Fixture::new(true);
    let (long, short) = (f.song(600), f.song(1));
    f.queue(&[long]);
    f.started(long);
    f.queue(&[short]);
    assert_eq!(f.next_ready(), short);
    assert!(f.waveforms.ready(long).is_none());
    f.nothing_more();
    assert!(f.is_kept(short));
    assert!(!f.is_kept(long));
}

#[test]
fn the_playing_song_goes_before_a_next_one_under_way() {
    let f = Fixture::new(true);
    let (first, long, jumped_to) = (f.song(1), f.song(600), f.song(1));
    f.queue(&[first, long]);
    assert_eq!(f.next_ready(), first);
    f.started(long);
    f.queue(&[jumped_to, long]);
    assert_eq!(f.next_ready(), jumped_to);
}

#[test]
fn turning_it_off_stops_the_analysis_under_way() {
    let f = Fixture::new(true);
    let long = f.song(600);
    f.queue(&[long]);
    f.started(long);
    f.turn(false);
    f.nothing_more();
    assert!(!f.is_kept(long));
    // And a change to the Queue doesn't start it again.
    f.files.asked.lock().unwrap().clear();
    f.queue(&[long]);
    f.nothing_more();
    assert!(f.files.asked.lock().unwrap().is_empty());
}

#[test]
fn a_cloud_only_song_waits_until_the_app_has_downloaded_it() {
    let f = Fixture::new(true);
    let (cloud, next) = (f.song(1), f.song(1));
    let Availability::Local(path) = f.files.availability(cloud) else {
        unreachable!()
    };
    f.set(cloud, Availability::CloudOnly);
    f.queue(&[cloud, next]);
    assert_eq!(f.next_ready(), next);
    f.nothing_more();

    f.set(cloud, Availability::Local(path));
    f.waveforms.look_again();
    assert_eq!(f.next_ready(), cloud);
}

#[test]
fn a_song_that_cannot_be_analysed_is_tried_again_when_it_next_plays() {
    let f = Fixture::new(true);
    let path = f.dir.path().join("damaged.wav");
    std::fs::write(&path, b"not audio").unwrap();
    let (damaged, next) = (SongId(Uuid::new_v4()), f.song(1));
    f.set(damaged, Availability::Local(path.clone()));
    f.queue(&[damaged, next]);
    assert_eq!(f.next_ready(), next);

    // Not over and over while it plays.
    write_tone(&path, 1);
    f.waveforms.look_again();
    f.nothing_more();
    f.waveforms.playing(damaged);
    assert_eq!(f.next_ready(), damaged);
}

#[test]
fn a_waveform_is_kept_for_the_next_start() {
    let f = Fixture::new(true);
    let song = f.song(1);
    f.queue(&[song]);
    f.next_ready();
    assert!(f.dir.path().join("app/waveforms/waveforms.db").exists());
}

#[test]
fn the_choices_survive_a_restart_and_start_at_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let defaults = serde_json::json!({
        "on": false, "colours": "warm", "shape": "bars", "sides": "one", "height": "medium",
    });
    assert_eq!(serde_json::to_value(load(&data(&dir))).unwrap(), defaults);

    let f = Fixture::new(false);
    let chosen = serde_json::json!({
        "on": true, "colours": "layers", "shape": "filled", "sides": "mirrored", "height": "tall",
    });
    let settings = serde_json::from_value(chosen.clone()).unwrap();
    f.waveforms.save(settings).unwrap();
    // Read back from `device.json`, as at the next start.
    assert_eq!(serde_json::to_value(load(&data(&f.dir))).unwrap(), chosen);
}
