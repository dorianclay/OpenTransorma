//! Finding Songs' files for the Queue, from the Library Database, and handing the
//! player each Song's measured loudness before it plays.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use opentransorma_core::library::songs::SongLocation;
use opentransorma_core::playback::{
    EqSettings, GainMode, Loudness, OutputDevice, Player, PlayerError, PlayerEvent, PlayerStatus,
};
use opentransorma_core::queue::{Availability, SongFiles, SongId};

/// Looks Songs up in the open Library.
pub trait SongLookup: Send + Sync {
    /// The Song's file on this device and what the Library Database says about it;
    /// `None` if there is no such Song (or no Library is open).
    fn locate(&self, song: SongId) -> Option<(PathBuf, SongLocation)>;

    /// The stored loudness of the Song whose file is at `path`, if it was measured.
    fn loudness(&self, path: &Path) -> Option<Loudness>;
}

/// A [`SongFiles`] backed by the Library Database.
///
/// A Cloud-only Song is fetched by reading its file on a thread of its own: playback
/// threads don't forbid downloads, so the provider downloads the whole file. Songs
/// fetched this session count as local from then on, until the next scan records it.
pub struct LibrarySongFiles {
    lookup: Arc<dyn SongLookup>,
    fetching: Mutex<HashSet<SongId>>,
    fetched: Arc<Mutex<HashSet<SongId>>>,
    /// Where finished fetches are reported, for `QueueController::fetch_finished`.
    done: mpsc::Sender<(SongId, Result<(), String>)>,
}

impl LibrarySongFiles {
    pub fn new(
        lookup: Arc<dyn SongLookup>,
        done: mpsc::Sender<(SongId, Result<(), String>)>,
    ) -> Self {
        Self {
            lookup,
            fetching: Mutex::default(),
            fetched: Arc::default(),
            done,
        }
    }

    /// Records a finished fetch. Called by the fetch thread, and by whoever drains
    /// `done`, before telling the Queue.
    fn finish(&self, song: SongId) {
        self.fetching.lock().unwrap().remove(&song);
    }
}

impl SongFiles for LibrarySongFiles {
    fn availability(&self, song: SongId) -> Availability {
        let Some((path, location)) = self.lookup.locate(song) else {
            return Availability::Missing;
        };
        if location.status == "missing" {
            return Availability::Missing;
        }
        if location.cloud_only && !self.fetched.lock().unwrap().contains(&song) {
            if self.fetching.lock().unwrap().contains(&song) {
                return Availability::Downloading;
            }
            return Availability::CloudOnly;
        }
        Availability::Local(path)
    }

    fn start_fetch(&self, song: SongId) {
        if !self.fetching.lock().unwrap().insert(song) {
            return;
        }
        let Some((path, _)) = self.lookup.locate(song) else {
            self.finish(song);
            let _ = self
                .done
                .send((song, Err("the song is no longer in the library".into())));
            return;
        };
        let (fetched, done) = (Arc::clone(&self.fetched), self.done.clone());
        let spawned = std::thread::Builder::new()
            .name("fetch".into())
            .spawn(move || {
                let result = download(&path).map_err(|e| e.to_string());
                if result.is_ok() {
                    fetched.lock().unwrap().insert(song);
                }
                let _ = done.send((song, result));
            });
        if let Err(e) = spawned {
            self.finish(song);
            let _ = self.done.send((song, Err(e.to_string())));
        }
    }
}

/// Called when a fetch result is drained, so the Song is no longer "downloading".
pub fn fetch_drained(files: &LibrarySongFiles, song: SongId) {
    files.finish(song);
}

/// Reading a Cloud-only file downloads all of it (docs/spec/scanning.md).
fn download(path: &Path) -> std::io::Result<()> {
    let mut file = std::fs::File::open(path)?;
    let mut byte = [0u8; 1];
    file.read(&mut byte).map(drop)
}

/// The engine, plus each Song's measured loudness from the Library Database, handed
/// over just before the Song plays or is lined up to follow.
pub struct LibraryPlayer {
    engine: Arc<dyn Player>,
    lookup: Arc<dyn SongLookup>,
}

impl LibraryPlayer {
    pub fn new(engine: Arc<dyn Player>, lookup: Arc<dyn SongLookup>) -> Self {
        Self { engine, lookup }
    }

    fn prepare(&self, path: &Path) {
        if let Some(loudness) = self.lookup.loudness(path) {
            self.engine.set_loudness(path, loudness);
        }
    }
}

impl Player for LibraryPlayer {
    fn play(&self, path: &Path) -> Result<(), PlayerError> {
        self.prepare(path);
        self.engine.play(path)
    }
    fn set_next(&self, path: Option<&Path>) -> Result<(), PlayerError> {
        if let Some(path) = path {
            self.prepare(path);
        }
        self.engine.set_next(path)
    }
    fn pause(&self) {
        self.engine.pause()
    }
    fn resume(&self) -> Result<(), PlayerError> {
        self.engine.resume()
    }
    fn stop(&self) {
        self.engine.stop()
    }
    fn seek(&self, position: Duration) -> Result<(), PlayerError> {
        self.engine.seek(position)
    }
    fn set_volume(&self, volume: f32) {
        self.engine.set_volume(volume)
    }
    fn status(&self) -> PlayerStatus {
        self.engine.status()
    }
    fn output_devices(&self) -> Result<Vec<OutputDevice>, PlayerError> {
        self.engine.output_devices()
    }
    fn set_output_device(&self, id: Option<&str>) -> Result<(), PlayerError> {
        self.engine.set_output_device(id)
    }
    fn subscribe(&self) -> mpsc::Receiver<PlayerEvent> {
        self.engine.subscribe()
    }
    fn set_normalization(&self, on: bool) {
        self.engine.set_normalization(on)
    }
    fn set_eq(&self, eq: &EqSettings) {
        self.engine.set_eq(eq)
    }
    fn set_gain_mode(&self, mode: GainMode) {
        self.engine.set_gain_mode(mode)
    }
    fn set_loudness(&self, path: &Path, loudness: Loudness) {
        self.engine.set_loudness(path, loudness)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use uuid::Uuid;

    use super::*;

    #[derive(Default)]
    struct FakeLibrary {
        songs: HashMap<SongId, (PathBuf, SongLocation)>,
    }

    impl FakeLibrary {
        fn with(mut self, id: SongId, path: &Path, status: &str, cloud_only: bool) -> Self {
            self.songs.insert(
                id,
                (
                    path.to_owned(),
                    SongLocation {
                        rel_path: path.file_name().unwrap().to_string_lossy().into_owned(),
                        status: status.into(),
                        cloud_only,
                    },
                ),
            );
            self
        }
    }

    impl SongLookup for FakeLibrary {
        fn locate(&self, song: SongId) -> Option<(PathBuf, SongLocation)> {
            self.songs.get(&song).cloned()
        }
        fn loudness(&self, _path: &Path) -> Option<Loudness> {
            None
        }
    }

    fn id() -> SongId {
        SongId(Uuid::new_v4())
    }

    #[test]
    fn a_present_local_song_plays_from_its_path() {
        let song = id();
        let path = Path::new("/m/Music/A/x.flac");
        let lookup = FakeLibrary::default().with(song, path, "present", false);
        let (tx, _rx) = mpsc::channel();
        let files = LibrarySongFiles::new(Arc::new(lookup), tx);
        assert_eq!(files.availability(song), Availability::Local(path.into()));
    }

    #[test]
    fn missing_and_unknown_songs_are_missing() {
        let (gone, unknown) = (id(), id());
        let lookup = FakeLibrary::default().with(gone, Path::new("/m/x.flac"), "missing", false);
        let (tx, _rx) = mpsc::channel();
        let files = LibrarySongFiles::new(Arc::new(lookup), tx);
        assert_eq!(files.availability(gone), Availability::Missing);
        assert_eq!(files.availability(unknown), Availability::Missing);
    }

    #[test]
    fn a_cloud_only_song_is_fetched_by_reading_it_then_plays_locally() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cloud.flac");
        std::fs::write(&path, b"audio").unwrap();
        let song = id();
        let lookup = FakeLibrary::default().with(song, &path, "present", true);
        let (tx, rx) = mpsc::channel();
        let files = LibrarySongFiles::new(Arc::new(lookup), tx);

        assert_eq!(files.availability(song), Availability::CloudOnly);
        files.start_fetch(song);
        let (fetched, result) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((fetched, result), (song, Ok(())));
        fetch_drained(&files, song);

        assert_eq!(files.availability(song), Availability::Local(path));
    }

    #[test]
    fn a_failed_fetch_is_reported_and_the_song_stays_cloud_only() {
        let dir = tempfile::tempdir().unwrap();
        let song = id();
        let lookup =
            FakeLibrary::default().with(song, &dir.path().join("gone.flac"), "present", true);
        let (tx, rx) = mpsc::channel();
        let files = LibrarySongFiles::new(Arc::new(lookup), tx);

        files.start_fetch(song);
        assert_eq!(files.availability(song), Availability::Downloading);
        let (_, result) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(result.is_err());
        fetch_drained(&files, song);
        assert_eq!(files.availability(song), Availability::CloudOnly);
    }
}
