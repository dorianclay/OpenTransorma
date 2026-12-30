//! The waveform in the player bar (docs/spec/waveform.md): the worker that prepares
//! waveforms while the app plays, the user's choices, and thin commands over both.
//!
//! One thread analyses, one Song at a time: the playing Song, then the next in the
//! Queue. It is told to look again whenever the Queue changes, works out for itself what
//! is wanted now, and drops an analysis partway once its Song isn't. Nothing waits for it.
//! While the option is off it does nothing at all.
//!
//! Event: `waveform-ready`, a Song's id, when its waveform can be read with the
//! [`waveform`] command. Both name the Song, so the UI can't show one for another.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use opentransorma_core::app_data::AppData;
use opentransorma_core::queue::{Availability, SongFiles, SongId};
use opentransorma_core::waveform::{self as core, Waveform, WaveformCache, WaveformError};
use serde::{Deserialize, Serialize};
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{SharedQueue, blocking, err};

/// The setting's name in `device.json`.
const KEY: &str = "waveform";

/// The user's choices (Settings → Appearance → Play bar). The defaults are the spec's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WaveformSettings {
    on: bool,
    colours: Colours,
    shape: Shape,
    sides: Sides,
    height: Height,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Colours {
    #[default]
    Warm,
    Dj,
    Layers,
    Accent,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Shape {
    #[default]
    Bars,
    Filled,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Sides {
    #[default]
    One,
    Mirrored,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Height {
    Short,
    #[default]
    Medium,
    Tall,
}

/// The playing Song, then the next one.
type UpNext = Box<dyn Fn() -> Vec<SongId> + Send + Sync>;
type Announce = Box<dyn Fn(SongId) + Send + Sync>;

enum Outcome {
    Ready(Waveform),
    /// It can't be analysed. Tried again the next time the Song plays.
    Failed,
    /// Its file isn't on this device. Looked at again whenever something changes.
    NotHere,
}

#[derive(Default)]
struct Inner {
    on: bool,
    /// Something changed since the worker last looked.
    changed: bool,
    /// What the Queue wanted then, most urgent first.
    wanted: Vec<SongId>,
    /// How it went, for wanted Songs only.
    outcomes: HashMap<SongId, Outcome>,
}

impl Inner {
    /// The Song to analyse now.
    fn pick(&self) -> Option<SongId> {
        let open = |song: &&SongId| !self.outcomes.contains_key(song);
        self.wanted.iter().find(open).copied()
    }
}

/// Waveforms in the running app, managed by Tauri.
pub struct Waveforms {
    data: AppData,
    cache: WaveformCache,
    up_next: UpNext,
    files: Arc<dyn SongFiles>,
    announce: Announce,
    inner: Mutex<Inner>,
    wake: Condvar,
}

/// Starts the worker and lets commands reach it.
pub fn start(
    app: &AppHandle,
    data: AppData,
    queue: SharedQueue,
    files: Arc<dyn SongFiles>,
) -> io::Result<Arc<Waveforms>> {
    let handle = app.clone();
    let waveforms = Waveforms::start(
        data,
        Box::new(move || match queue.lock().unwrap().as_ref() {
            Some(controller) => controller.playing_and_next(),
            None => Vec::new(),
        }),
        files,
        Box::new(move |song| {
            let _ = handle.emit("waveform-ready", song);
        }),
    )?;
    app.manage(Arc::clone(&waveforms));
    Ok(waveforms)
}

impl Waveforms {
    fn start(
        data: AppData,
        up_next: UpNext,
        files: Arc<dyn SongFiles>,
        announce: Announce,
    ) -> io::Result<Arc<Self>> {
        let on = load(&data).on;
        let waveforms = Arc::new(Self {
            cache: WaveformCache::new(&data),
            data,
            up_next,
            files,
            announce,
            inner: Mutex::new(Inner {
                on,
                changed: true,
                ..Default::default()
            }),
            wake: Condvar::new(),
        });
        let me = Arc::clone(&waveforms);
        std::thread::Builder::new()
            .name("waveforms".into())
            .spawn(move || me.work())?;
        Ok(waveforms)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The Queue, or what is on this device, changed. Never waits.
    pub fn look_again(&self) {
        self.lock().changed = true;
        self.wake.notify_all();
    }

    /// `song` started playing: if it couldn't be analysed before, try again.
    pub fn playing(&self, song: SongId) {
        let mut inner = self.lock();
        if let Some(Outcome::Failed) = inner.outcomes.get(&song) {
            inner.outcomes.remove(&song);
        }
        drop(inner);
        self.look_again();
    }

    /// The worker.
    fn work(&self) {
        loop {
            drop(
                self.wake
                    .wait_while(self.lock(), |i| !i.changed)
                    .unwrap_or_else(|e| e.into_inner()),
            );
            while let Some(song) = self.pick() {
                let Some(outcome) = self.analyse(song) else {
                    continue;
                };
                let ready = matches!(outcome, Outcome::Ready(_));
                {
                    let mut inner = self.lock();
                    if !inner.wanted.contains(&song) {
                        continue;
                    }
                    inner.outcomes.insert(song, outcome);
                }
                if ready {
                    (self.announce)(song);
                }
            }
        }
    }

    /// The Song to analyse now, by the Queue as it is now.
    fn pick(&self) -> Option<SongId> {
        let on = {
            let mut inner = self.lock();
            if !std::mem::take(&mut inner.changed) {
                return inner.pick();
            }
            inner.on
        };
        // Not while holding `inner`: the Queue may be busy for a while.
        let wanted = if on { (self.up_next)() } else { Vec::new() };
        let mut inner = self.lock();
        inner.wanted = if inner.on { wanted } else { Vec::new() };
        let Inner {
            wanted, outcomes, ..
        } = &mut *inner;
        outcomes
            .retain(|song, outcome| wanted.contains(song) && !matches!(outcome, Outcome::NotHere));
        inner.pick()
    }

    /// `None` when the Song stopped being the one to analyse.
    fn analyse(&self, song: SongId) -> Option<Outcome> {
        // Asks the Library, which knows Cloud-only Songs on every OS and those the app
        // downloaded to play since.
        let Availability::Local(path) = self.files.availability(song) else {
            return Some(Outcome::NotHere);
        };
        let wanted = || self.pick() == Some(song);
        match core::waveform(&path, &self.cache, &wanted) {
            Ok(waveform) => Some(Outcome::Ready(waveform)),
            Err(WaveformError::Dropped) => None,
            Err(WaveformError::CloudOnly) => Some(Outcome::NotHere),
            Err(e) => {
                // The log file is for sharing (#168).
                log::info!("no waveform for a song: {e}");
                log::debug!("that was {}", path.display());
                Some(Outcome::Failed)
            }
        }
    }

    fn ready(&self, song: SongId) -> Option<Vec<u8>> {
        match self.lock().outcomes.get(&song) {
            Some(Outcome::Ready(waveform)) => Some(waveform.as_bytes().to_vec()),
            _ => None,
        }
    }

    fn save(&self, settings: WaveformSettings) -> Result<(), String> {
        self.data.set_device_setting(KEY, &settings).map_err(err)?;
        let mut inner = self.lock();
        let turned = inner.on != settings.on;
        inner.on = settings.on;
        drop(inner);
        if turned {
            self.look_again();
        }
        Ok(())
    }
}

fn load(data: &AppData) -> WaveformSettings {
    data.device_setting(KEY)
        .unwrap_or_else(|e| {
            log::warn!("couldn't read the waveform's settings: {e}");
            None
        })
        .unwrap_or_default()
}

// ---- Commands ------------------------------------------------------------------------

type Shared<'a> = State<'a, Arc<Waveforms>>;

/// A Song's waveform as raw bytes (`opentransorma_core::waveform::Waveform`); empty while
/// there is none. Only the playing Song and the next one have one here.
#[tauri::command]
pub fn waveform(song: SongId, waveforms: Shared<'_>) -> Response {
    Response::new(waveforms.ready(song).unwrap_or_default())
}

#[tauri::command]
pub async fn waveform_settings(waveforms: Shared<'_>) -> Result<WaveformSettings, String> {
    let waveforms = Arc::clone(&waveforms);
    blocking(move || Ok(load(&waveforms.data))).await
}

/// Saves the choices on this device and applies the switch now.
#[tauri::command]
pub async fn waveform_save_settings(
    settings: WaveformSettings,
    waveforms: Shared<'_>,
) -> Result<(), String> {
    let waveforms = Arc::clone(&waveforms);
    blocking(move || waveforms.save(settings)).await
}

#[cfg(test)]
mod tests;
