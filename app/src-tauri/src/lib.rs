//! The Tauri shell: a thin layer over `opentransorma-core`.

/// Reports the core crate's version, proving the UI ↔ core wiring.
#[tauri::command]
fn core_version() -> &'static str {
    opentransorma_core::version()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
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
        .invoke_handler(tauri::generate_handler![core_version])
        .run(tauri::generate_context!())
        .expect("error while running OpenTransorma");
}
