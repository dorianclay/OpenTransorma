//! The app icon this device chose (Settings → Appearance → App icon, #155): a crate
//! colour and an optional tile, kept in `device.json` under `"appIcon"` and applied
//! while the app runs and at every start.
//!
//! - macOS: the Dock icon, through `NSApplication.applicationIconImage` (on the main
//!   thread). The default icon hands the Dock back the bundle's own.
//! - Windows and Linux: the main window's icon (title bar and taskbar).
//!
//! The bundle's icon (Finder, Explorer, the Dock before launch) is always the default:
//! see [`bundle`].

pub mod art;
pub mod bundle;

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
pub fn apply_saved(app: &AppHandle, data: &AppData) {
    let settings = load(data);
    if !settings.is_default()
        && let Err(e) = apply(app, &settings)
    {
        log::warn!("couldn't set the app icon: {e}");
    }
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
    let png = (!settings.is_default()).then(|| bundle::icon_png(settings, 1024));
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
