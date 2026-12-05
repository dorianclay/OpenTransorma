//! Saving the Queue in app-data, per device (docs/spec/queue-and-playback.md, "Saved
//! per device").
//!
//! The Queue holds one Library's Songs, so each Library has its own file on each
//! device: `<app-data>/libraries/<library_id>/queue.json`, next to its working copy.
//! It never goes in the Library Database. Written atomically, like `device.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::Queue;
use crate::app_data::{AppData, AppDataError, read_json, write_json_atomic};
use crate::library::LibraryId;

const VERSION: u32 = 1;

/// The Queue (with origins), the current position, shuffle and repeat, as saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedQueue {
    pub queue: Queue,
    /// How far into the current Song playback was.
    pub position_ms: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FileRef<'a> {
    version: u32,
    #[serde(flatten)]
    saved: &'a SavedQueue,
}

/// Where one Library's Queue is saved on this device.
#[derive(Debug, Clone)]
pub struct QueueStore {
    path: PathBuf,
}

impl QueueStore {
    pub fn for_library(app_data: &AppData, library: LibraryId) -> Self {
        Self::at(app_data.library_dir(library).join("queue.json"))
    }

    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The saved Queue, or `None` if there isn't one, or it was saved by a newer app
    /// in a format this one can't read (it is then left alone until overwritten).
    pub fn load(&self) -> Result<Option<SavedQueue>, AppDataError> {
        let Some(file) = read_json::<serde_json::Value>(&self.path)? else {
            return Ok(None);
        };
        let version = file.get("version").and_then(serde_json::Value::as_u64);
        if version.is_none_or(|v| v > u64::from(VERSION)) {
            return Ok(None);
        }
        serde_json::from_value(file)
            .map(Some)
            .map_err(|source| AppDataError::Damaged {
                path: self.path.clone(),
                source,
            })
    }

    pub fn save(&self, saved: &SavedQueue) -> Result<(), AppDataError> {
        write_json_atomic(
            &self.path,
            &FileRef {
                version: VERSION,
                saved,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::test_support::*;
    use crate::queue::{Repeat, ShuffleRng};

    #[test]
    fn the_queue_position_shuffle_and_repeat_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let app = AppData::at(dir.path());
        let library = LibraryId::new();
        let mut rng = ShuffleRng::seeded(1);
        let mut queue = Queue::new();
        queue.replace(songs(10), 3, album(), 0, &mut rng);
        queue.add(vec![song(20, "x")]);
        queue.set_shuffle(true, &mut rng);
        queue.set_repeat(Repeat::All);
        let saved = SavedQueue {
            queue,
            position_ms: 61_500,
        };

        QueueStore::for_library(&app, library).save(&saved).unwrap();
        let loaded = QueueStore::for_library(&app, library).load().unwrap();

        assert_eq!(loaded, Some(saved.clone()));
        // Shuffle off still knows the original order after a restart.
        let mut queue = loaded.unwrap().queue;
        queue.set_shuffle(false, &mut rng);
        assert_eq!(
            numbers(queue.entries()),
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 20]
        );
    }

    #[test]
    fn each_library_has_its_own_queue_in_app_data() {
        let dir = tempfile::tempdir().unwrap();
        let app = AppData::at(dir.path());
        let library = LibraryId::new();
        let store = QueueStore::for_library(&app, library);

        assert_eq!(
            store.path(),
            dir.path()
                .join("libraries")
                .join(library.to_string())
                .join("queue.json")
        );
        assert_eq!(
            QueueStore::for_library(&app, LibraryId::new())
                .load()
                .unwrap(),
            None
        );
    }

    #[test]
    fn nothing_saved_loads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            QueueStore::at(dir.path().join("q.json")).load().unwrap(),
            None
        );
    }

    #[test]
    fn a_queue_from_a_newer_app_is_not_misread() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("queue.json");
        std::fs::write(&path, r#"{"version":99,"tracks":[]}"#).unwrap();
        assert_eq!(QueueStore::at(&path).load().unwrap(), None);
    }

    #[test]
    fn a_damaged_file_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("queue.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert!(matches!(
            QueueStore::at(&path).load(),
            Err(AppDataError::Damaged { .. })
        ));
    }
}
