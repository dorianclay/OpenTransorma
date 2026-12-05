//! Self-updates (docs/spec/packaging.md): the Tauri updater reads `latest.json` from
//! GitHub Releases, and the process plugin relaunches the app once an update is
//! installed. The UI decides when to do either (`app/src/updates/`); nothing here
//! installs on its own.

use tauri::utils::config::BundleType;
use tauri::utils::platform::bundle_type;
use tauri::{AppHandle, Runtime};

/// Registers the plugins from the app's `setup`. The updater is left out where the app
/// can't or mustn't replace itself, so the UI's update check fails and it stays quiet.
pub fn register<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    app.plugin(tauri_plugin_process::init())?;
    if self_updates(cfg!(debug_assertions), bundle_type()) {
        app.plugin(tauri_plugin_updater::Builder::new().build())?;
    }
    Ok(())
}

/// Whether this build updates itself: release builds on macOS and Windows, and the
/// AppImage on Linux. `.deb` and `.rpm` installs update through the system's package
/// manager instead, and a development build has nothing to update.
fn self_updates(debug_build: bool, bundle: Option<BundleType>) -> bool {
    if debug_build {
        return false;
    }
    if cfg!(target_os = "linux") {
        matches!(bundle, Some(BundleType::AppImage))
    } else {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn development_builds_never_update() {
        assert!(!self_updates(true, Some(BundleType::AppImage)));
        assert!(!self_updates(true, Some(BundleType::Nsis)));
        assert!(!self_updates(true, None));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn on_linux_only_the_appimage_updates_itself() {
        assert!(self_updates(false, Some(BundleType::AppImage)));
        assert!(!self_updates(false, Some(BundleType::Deb)));
        assert!(!self_updates(false, Some(BundleType::Rpm)));
        assert!(!self_updates(false, None));
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn release_builds_update_on_macos_and_windows() {
        assert!(self_updates(false, Some(BundleType::App)));
        assert!(self_updates(false, Some(BundleType::Nsis)));
        assert!(self_updates(false, Some(BundleType::Msi)));
    }
}
