//! The Tauri shell: a thin layer over `opentransorma-core`.

use std::path::PathBuf;

use opentransorma_core::playback::{Player, PlayerStatus};
use opentransorma_core::scan::{self, SongEntry};
use tauri::State;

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

#[tauri::command]
fn play(path: PathBuf, player: State<'_, Player>) -> Result<PlayerStatus, String> {
    player.play(&path).map_err(|e| e.to_string())?;
    Ok(player.status())
}

#[tauri::command]
fn pause(player: State<'_, Player>) -> PlayerStatus {
    player.pause();
    player.status()
}

#[tauri::command]
fn resume(player: State<'_, Player>) -> PlayerStatus {
    player.resume();
    player.status()
}

#[tauri::command]
fn player_status(player: State<'_, Player>) -> PlayerStatus {
    player.status()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Player::new())
        .setup(|app| {
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            core_version,
            list_songs,
            play,
            pause,
            resume,
            player_status
        ])
        .run(tauri::generate_context!())
        .expect("error while running OpenTransorma");
}
