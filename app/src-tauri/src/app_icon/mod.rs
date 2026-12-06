//! The app icon this device chose (Settings → Appearance → App icon, #155): a crate
//! colour and an optional tile, kept in `device.json` under `"appIcon"` and applied
//! while the app runs and at every start.
//!
//! - macOS: the Dock icon, through `NSApplication.applicationIconImage` (on the main
//!   thread). The default icon hands the Dock back the bundle's own. While the app isn't
//!   running, the Dock tile plug-in shows it: see [`dock_tile`].
//! - Windows and Linux: the main window's icon (title bar and taskbar).
//!
//! The bundle's icon (Finder, Explorer) is always the default: see [`bundle`].

pub mod art;
pub mod bundle;
#[cfg(target_os = "macos")]
pub mod dock_tile;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use opentransorma_core::app_data::AppData;
use serde::Serialize;
use tauri::AppHandle;

use crate::{Shared, err};
use art::{AppIconSettings, CRATE_PRESETS, TILE_PRESETS, hex};

const KEY: &str = "appIcon";

/// This device's choice, or the default when none is saved (or it can't be understood).
pub fn load(data: &AppData) -> AppIconSettings {
    match data.device_setting(KEY) {
        Ok(settings) => settings.unwrap_or_default(),
        Err(e) => {
            log::warn!("couldn't read the app icon setting: {e}");
            AppIconSettings::default()
        }
    }
}

/// At start: applies the saved icon, unless it is the default the bundle already shows.
/// On macOS it always refreshes the Dock tile plug-in's copy, so it matches `device.json`.
pub fn apply_saved(app: &AppHandle, data: &AppData) {
    let settings = load(data);
    let result = if settings.is_default() {
        publish_dock_tile(app, None)
    } else {
        apply(app, &settings)
    };
    if let Err(e) = result {
        log::warn!("couldn't set the app icon: {e}");
    }
}

/// Leaves the Dock tile plug-in `png` (`None`: the default) in the app's preferences.
#[cfg(target_os = "macos")]
fn publish_dock_tile(app: &AppHandle, png: Option<&[u8]>) -> Result<(), String> {
    dock_tile::publish(&app.config().identifier, png)
}

#[cfg(not(target_os = "macos"))]
fn publish_dock_tile(_app: &AppHandle, _png: Option<&[u8]>) -> Result<(), String> {
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Swatch {
    name: String,
    /// The colour a swatch shows; for tiles, its top and bottom colours.
    colour: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    bottom: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppIconView {
    settings: AppIconSettings,
    crates: Vec<Swatch>,
    tiles: Vec<Swatch>,
    /// `macos`, `windows` or `linux`: what Settings calls the file manager.
    platform: &'static str,
}

/// The saved choice and the presets.
#[tauri::command]
pub fn app_icon_settings(state: Shared<'_>) -> AppIconView {
    AppIconView {
        settings: load(&state.data),
        crates: CRATE_PRESETS
            .iter()
            .map(|c| Swatch {
                name: c.name(),
                colour: hex(c.palette().mid),
                bottom: None,
            })
            .collect(),
        tiles: TILE_PRESETS
            .iter()
            .map(|t| {
                let (top, bottom) = t.gradient();
                Swatch {
                    name: t.name(),
                    colour: hex(top),
                    bottom: Some(hex(bottom)),
                }
            })
            .collect(),
        platform: std::env::consts::OS,
    }
}

/// Saves the choice on this device and applies it now.
#[tauri::command]
pub fn set_app_icon(
    settings: AppIconSettings,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    state.data.set_device_setting(KEY, &settings).map_err(err)?;
    apply(&app, &settings)
}

/// The icon `settings` describe, `size` pixels square, as a PNG data URL (Settings'
/// preview).
#[tauri::command]
pub async fn app_icon_preview(settings: AppIconSettings, size: u32) -> Result<String, String> {
    let size = size.clamp(16, 1024);
    crate::blocking(move || {
        let png = bundle::icon_png(&settings, size);
        Ok(format!("data:image/png;base64,{}", BASE64.encode(png)))
    })
    .await
}

#[cfg(target_os = "macos")]
fn apply(app: &AppHandle, settings: &AppIconSettings) -> Result<(), String> {
    use objc2::AllocAnyThread;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    // The default: the bundle's own icon, which the Dock gets back from `nil`.
    let png = dock_tile::image(settings);
    // For the Dock while the app isn't running; the live icon below doesn't depend on it.
    if let Err(e) = publish_dock_tile(app, png.as_deref()) {
        log::warn!("couldn't save the icon for the Dock tile plug-in: {e}");
    }
    app.run_on_main_thread(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let image = png
            .and_then(|bytes| NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(&bytes)));
        // SAFETY: on the main thread; `nil` restores the bundle's icon (Apple's docs).
        unsafe {
            NSApplication::sharedApplication(mtm).setApplicationIconImage(image.as_deref());
        }
    })
    .map_err(err)
}

#[cfg(not(target_os = "macos"))]
fn apply(app: &AppHandle, settings: &AppIconSettings) -> Result<(), String> {
    use tauri::Manager;
    use tauri::image::Image;

    const SIZE: u32 = 256;
    let Some(window) = app.get_webview_window("main") else {
        return Ok(());
    };
    window
        .set_icon(Image::new_owned(art::render(settings, SIZE), SIZE, SIZE))
        .map_err(err)
}
