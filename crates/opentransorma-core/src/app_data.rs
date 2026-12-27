//! This device's app-data folder: `device.json`, `libraries.json` and each Library's
//! working copy (docs/spec/library-database.md, "Where it lives").
//!
//! The caller chooses the folder (the Tauri app passes the platform's app-data path), so
//! nothing here depends on a UI or on global state.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::library::LibraryId;

#[derive(Debug, thiserror::Error)]
pub enum AppDataError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path} is damaged: {source}")]
    Damaged {
        path: PathBuf,
        source: serde_json::Error,
    },
}

/// This device, as recorded in `device.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub device_id: Uuid,
    /// Device settings (output device, EQ, window, theme) added by later features.
    /// Kept as-is so an older app never drops a newer app's settings.
    #[serde(flatten)]
    pub settings: serde_json::Map<String, serde_json::Value>,
}

/// One entry in `libraries.json`: a Library this device knows about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownLibrary {
    pub library_id: LibraryId,
    /// Where the Root Folder is on this device.
    pub root_folder: PathBuf,
    /// Unix milliseconds.
    pub last_opened_at: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct LibrariesFile {
    libraries: Vec<KnownLibrary>,
    #[serde(flatten)]
    other: serde_json::Map<String, serde_json::Value>,
}

/// Held while `device.json` is read, changed and written back, so settings saved from
/// different threads at once never undo one another.
static CHANGING_DEVICE: Mutex<()> = Mutex::new(());

/// The app-data folder, e.g. `~/Library/Application Support/OpenTransorma` on macOS.
#[derive(Debug, Clone)]
pub struct AppData {
    dir: PathBuf,
    device_name: Option<String>,
}

impl AppData {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            device_name: None,
        }
    }

    /// Sets the name other devices see in this device's lease ("open on Dorian's
    /// MacBook"). The app passes the OS's computer name, which the core can't read
    /// portably.
    pub fn with_device_name(mut self, name: impl Into<String>) -> Self {
        self.device_name = Some(name.into());
        self
    }

    /// This device's name for leases: the one set by [`AppData::with_device_name`],
    /// else the host name from the environment, else a placeholder.
    pub fn device_name(&self) -> String {
        self.device_name
            .clone()
            .or_else(|| std::env::var("COMPUTERNAME").ok())
            .or_else(|| std::env::var("HOSTNAME").ok())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "Unknown device".to_owned())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Reads `device.json`, creating it with a new device ID the first time.
    ///
    /// A damaged file is reported, never replaced: replacing it would give this device
    /// a new identity.
    pub fn device(&self) -> Result<Device, AppDataError> {
        if let Some(device) = read_json(&self.dir.join("device.json"))? {
            return Ok(device);
        }
        let _changing = CHANGING_DEVICE.lock().unwrap_or_else(|e| e.into_inner());
        self.device_or_new()
    }

    /// [`AppData::device`], while [`CHANGING_DEVICE`] is held.
    fn device_or_new(&self) -> Result<Device, AppDataError> {
        let path = self.dir.join("device.json");
        if let Some(device) = read_json(&path)? {
            return Ok(device);
        }
        let device = Device {
            device_id: Uuid::new_v4(),
            settings: Default::default(),
        };
        write_json_atomic(&path, &device)?;
        Ok(device)
    }

    /// One device setting from `device.json`. `None` when it isn't set, or can't be
    /// read as a `T` (for example, written by a newer app); it is then left alone.
    pub fn device_setting<T: for<'de> Deserialize<'de>>(
        &self,
        key: &str,
    ) -> Result<Option<T>, AppDataError> {
        Ok(setting(&self.device()?, key))
    }

    /// Sets one device setting in `device.json`, keeping everything else.
    pub fn set_device_setting<T: Serialize>(
        &self,
        key: &str,
        value: &T,
    ) -> Result<(), AppDataError> {
        let _changing = CHANGING_DEVICE.lock().unwrap_or_else(|e| e.into_inner());
        self.write_device_setting(key, value)
    }

    /// Changes one device setting in place (from its default when it isn't set), with
    /// no other change to `device.json` in between.
    pub fn update_device_setting<T, R>(
        &self,
        key: &str,
        change: impl FnOnce(&mut T) -> R,
    ) -> Result<R, AppDataError>
    where
        T: Serialize + for<'de> Deserialize<'de> + Default,
    {
        let _changing = CHANGING_DEVICE.lock().unwrap_or_else(|e| e.into_inner());
        let device = self.device_or_new()?;
        let mut value = setting(&device, key).unwrap_or_default();
        let result = change(&mut value);
        self.write_device_setting(key, &value)?;
        Ok(result)
    }

    fn write_device_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<(), AppDataError> {
        let mut device = self.device_or_new()?;
        let value = serde_json::to_value(value).expect("settings always serialise");
        device.settings.insert(key.to_owned(), value);
        write_json_atomic(&self.dir.join("device.json"), &device)
    }

    /// The Libraries this device knows, most recently opened first.
    pub fn libraries(&self) -> Result<Vec<KnownLibrary>, AppDataError> {
        let mut libraries = self.read_libraries()?.libraries;
        libraries.sort_by_key(|l| std::cmp::Reverse(l.last_opened_at));
        Ok(libraries)
    }

    /// Adds or updates a Library in `libraries.json`.
    pub(crate) fn remember_library(&self, entry: KnownLibrary) -> Result<(), AppDataError> {
        let mut file = self.read_libraries()?;
        file.libraries.retain(|l| l.library_id != entry.library_id);
        file.libraries.push(entry);
        write_json_atomic(&self.libraries_path(), &file)
    }

    /// The folder holding one Library's working copy and other per-device files.
    pub(crate) fn library_dir(&self, id: LibraryId) -> PathBuf {
        self.dir.join("libraries").join(id.to_string())
    }

    fn libraries_path(&self) -> PathBuf {
        self.dir.join("libraries.json")
    }

    fn read_libraries(&self) -> Result<LibrariesFile, AppDataError> {
        Ok(read_json(&self.libraries_path())?.unwrap_or_default())
    }
}

fn setting<T: for<'de> Deserialize<'de>>(device: &Device, key: &str) -> Option<T> {
    serde_json::from_value(device.settings.get(key)?.clone()).ok()
}

/// Current time as Unix milliseconds.
pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub(crate) fn read_json<T: for<'de> Deserialize<'de>>(
    path: &Path,
) -> Result<Option<T>, AppDataError> {
    match std::fs::read(path) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|source| AppDataError::Damaged {
                    path: path.to_owned(),
                    source,
                })
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(AppDataError::Io {
            path: path.to_owned(),
            source,
        }),
    }
}

/// Writes a temp file, syncs it, then renames it over `path`, so a crash leaves either
/// the old file or the new one, never a torn one.
pub(crate) fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), AppDataError> {
    let io_err = |source| AppDataError::Io {
        path: path.to_owned(),
        source,
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(io_err)?;
    }
    let tmp = path.with_extension("json.tmp");
    let mut bytes = serde_json::to_vec_pretty(value).expect("app-data JSON always serialises");
    bytes.push(b'\n');
    let mut file = std::fs::File::create(&tmp).map_err(io_err)?;
    file.write_all(&bytes).map_err(io_err)?;
    file.sync_all().map_err(io_err)?;
    drop(file);
    std::fs::rename(&tmp, path).map_err(io_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_id_is_created_once_and_then_kept() {
        let dir = tempfile::tempdir().unwrap();
        let app = AppData::at(dir.path());

        let first = app.device().unwrap();
        let second = app.device().unwrap();

        assert_eq!(first.device_id, second.device_id);
        assert!(dir.path().join("device.json").exists());
    }

    #[test]
    fn device_settings_from_a_newer_app_are_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4();
        std::fs::write(
            dir.path().join("device.json"),
            format!(r#"{{"device_id":"{id}","theme":"dark"}}"#),
        )
        .unwrap();

        let device = AppData::at(dir.path()).device().unwrap();

        assert_eq!(device.device_id, id);
        assert_eq!(device.settings["theme"], "dark");
    }

    #[test]
    fn settings_saved_from_several_threads_never_undo_one_another() {
        let dir = tempfile::tempdir().unwrap();
        let app = AppData::at(dir.path());
        std::thread::scope(|s| {
            for thread in 0..4 {
                let app = &app;
                s.spawn(move || {
                    for i in 0..20 {
                        app.set_device_setting(&format!("mine-{thread}"), &i)
                            .unwrap();
                        app.update_device_setting("shared", |n: &mut u32| *n += 1)
                            .unwrap();
                    }
                });
            }
        });
        assert_eq!(app.device_setting("shared").unwrap(), Some(80));
        for thread in 0..4 {
            let mine = app.device_setting(&format!("mine-{thread}")).unwrap();
            assert_eq!(mine, Some(19));
        }
    }

    #[test]
    fn a_damaged_device_file_is_reported_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("device.json");
        std::fs::write(&path, "{ not json").unwrap();

        let result = AppData::at(dir.path()).device();

        assert!(matches!(result, Err(AppDataError::Damaged { .. })));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
    }

    #[test]
    fn remembers_libraries_most_recent_first() {
        let dir = tempfile::tempdir().unwrap();
        let app = AppData::at(dir.path());
        let entry = |at| KnownLibrary {
            library_id: LibraryId::new(),
            root_folder: PathBuf::from("/music"),
            last_opened_at: at,
        };
        let (old, new) = (entry(1), entry(2));
        app.remember_library(old.clone()).unwrap();
        app.remember_library(new.clone()).unwrap();
        // Re-remembering replaces rather than duplicates.
        app.remember_library(old.clone()).unwrap();

        assert_eq!(app.libraries().unwrap(), [new, old]);
    }
}
