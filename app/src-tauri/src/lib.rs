//! The Tauri shell: a thin layer over `opentransorma-core`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use opentransorma_core::playback::{AudioEngine, OutputDevice, Player, PlayerStatus};
use opentransorma_core::scan::{self, SongEntry};
use tauri::{Emitter, State};

/// The player, behind its trait so another engine can slot in.
type SharedPlayer = Arc<dyn Player>;

/// Reports the core crate's version, proving the UI ↔ core wiring.
#[tauri::command]
fn core_version() -> &'static str {
    opentransorma_core::version()
}

/// Lists the audio files under `folder` with their title and artist.
#[tauri::command]
async fn list_songs(folder: PathBuf) -> Result<Vec<SongEntry>, String> {
    tauri::async_runtime::spawn_blocking(move || scan::list_songs(&folder))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

/// Opening a Cloud-only Song waits for its download, so this runs off the main thread.
#[tauri::command]
async fn play(path: PathBuf, player: State<'_, SharedPlayer>) -> Result<PlayerStatus, String> {
    let player = Arc::clone(&player);
    tauri::async_runtime::spawn_blocking(move || {
        player.play(&path).map_err(|e| e.to_string())?;
        Ok(player.status())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn pause(player: State<'_, SharedPlayer>) -> PlayerStatus {
    player.pause();
    player.status()
}

#[tauri::command]
fn resume(player: State<'_, SharedPlayer>) -> Result<PlayerStatus, String> {
    player.resume().map_err(|e| e.to_string())?;
    Ok(player.status())
}

#[tauri::command]
fn stop(player: State<'_, SharedPlayer>) -> PlayerStatus {
    player.stop();
    player.status()
}

#[tauri::command]
fn seek(position_ms: u64, player: State<'_, SharedPlayer>) -> Result<PlayerStatus, String> {
    player
        .seek(Duration::from_millis(position_ms))
        .map_err(|e| e.to_string())?;
    Ok(player.status())
}

#[tauri::command]
fn set_volume(volume: f32, player: State<'_, SharedPlayer>) -> PlayerStatus {
    player.set_volume(volume);
    player.status()
}

#[tauri::command]
fn output_devices(player: State<'_, SharedPlayer>) -> Result<Vec<OutputDevice>, String> {
    player.output_devices().map_err(|e| e.to_string())
}

#[tauri::command]
fn set_output_device(
    id: Option<String>,
    player: State<'_, SharedPlayer>,
) -> Result<PlayerStatus, String> {
    player
        .set_output_device(id.as_deref())
        .map_err(|e| e.to_string())?;
    Ok(player.status())
}

#[tauri::command]
fn player_status(player: State<'_, SharedPlayer>) -> PlayerStatus {
    player.status()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let player: SharedPlayer = Arc::new(AudioEngine::new());
    let events = player.subscribe();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(player)
        .setup(|app| {
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }
            // Forward player events (a Song ending, the output device changing) to the UI.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                for event in events {
                    let _ = handle.emit("player-event", event);
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            core_version,
            list_songs,
            play,
            pause,
            resume,
            stop,
            seek,
            set_volume,
            output_devices,
            set_output_device,
            player_status
        ])
        .run(tauri::generate_context!())
        .expect("error while running OpenTransorma");
}
