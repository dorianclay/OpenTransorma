//! The app's side of the Dock tile plug-in (#157, `docktile/`), which shows the chosen
//! icon on a kept-in-Dock OpenTransorma while the app isn't running (macOS).
//!
//! The plug-in runs inside the Dock, not in the app, so the app leaves it the icon where
//! the Dock can read it: the rendered 1024px PNG in the app's own preferences domain (its
//! bundle identifier, `~/Library/Preferences/<identifier>.plist` through `cfprefsd`),
//! under [`KEY`]. Then it posts the distributed notification
//! `<identifier>`[`CHANGED_SUFFIX`] so a plug-in already loaded redraws at once. The
//! default icon removes the key: the plug-in clears its view and the Dock shows the
//! bundle's icon.

use super::art::AppIconSettings;
use super::bundle;

/// The preferences key holding the PNG. The plug-in reads the same key.
pub const KEY: &str = "DockTileIcon";
/// Appended to the bundle identifier: the notification the plug-in observes.
pub const CHANGED_SUFFIX: &str = ".DockTileIconChanged";

/// The size of the stored icon: the Dock's largest.
const SIZE: u32 = 1024;

/// What the plug-in should show for `settings`: the icon as a PNG, or `None` for the
/// default (the bundle's icon).
pub fn image(settings: &AppIconSettings) -> Option<Vec<u8>> {
    (!settings.is_default()).then(|| bundle::icon_png(settings, SIZE))
}

/// Stores `png` (or removes it, for `None`) in the preferences of `domain` and tells the
/// plug-in.
pub fn publish(domain: &str, png: Option<&[u8]>) -> Result<(), String> {
    store(domain, png)?;
    notify(domain);
    Ok(())
}

/// Stores `png` under [`KEY`] in the preferences of `domain`, or removes it.
pub fn store(domain: &str, png: Option<&[u8]>) -> Result<(), String> {
    use objc2_core_foundation::{
        CFData, CFPreferencesAppSynchronize, CFPreferencesSetAppValue, CFString,
    };

    let domain = CFString::from_str(domain);
    let key = CFString::from_static_str(KEY);
    let data = png.map(CFData::from_bytes);
    // SAFETY: the value is a CFData (a property list type) or `None`, which removes the
    // key.
    unsafe {
        CFPreferencesSetAppValue(&key, data.as_deref().map(|d| d.as_ref()), &domain);
    }
    if CFPreferencesAppSynchronize(&domain) {
        Ok(())
    } else {
        Err("couldn't save the Dock icon to the app's preferences".into())
    }
}

/// The PNG stored for `domain`, if any (what the plug-in reads).
#[cfg(test)]
pub fn stored(domain: &str) -> Option<Vec<u8>> {
    use objc2_core_foundation::{
        CFData, CFPreferencesAppSynchronize, CFPreferencesCopyAppValue, CFString,
    };

    let domain = CFString::from_str(domain);
    CFPreferencesAppSynchronize(&domain);
    CFPreferencesCopyAppValue(&CFString::from_static_str(KEY), &domain)?
        .downcast::<CFData>()
        .ok()
        .map(|data| data.to_vec())
}

/// Posts the notification the plug-in of `domain`'s app observes.
fn notify(domain: &str) {
    use objc2_core_foundation::{CFNotificationCenter, CFString};

    let Some(center) = CFNotificationCenter::distributed_center() else {
        return;
    };
    let name = CFString::from_str(&format!("{domain}{CHANGED_SUFFIX}"));
    // SAFETY: a distributed notification with no object and no user info.
    unsafe {
        center.post_notification(Some(&name), std::ptr::null(), None, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_icon::art::CrateColour;

    fn red() -> AppIconSettings {
        AppIconSettings {
            crate_colour: CrateColour::Red,
            ..AppIconSettings::default()
        }
    }

    #[test]
    fn the_default_stores_nothing() {
        assert_eq!(image(&AppIconSettings::default()), None);
    }

    #[test]
    fn another_choice_stores_the_1024px_icon() {
        let png = image(&red()).unwrap();
        assert_eq!(png, bundle::icon_png(&red(), 1024));
        assert_eq!(&png[1..4], b"PNG");
    }

    #[test]
    fn the_plug_in_reads_the_same_key_and_notification() {
        let code = include_str!("../../docktile/OpenTransormaDockTile.m");
        assert!(code.contains(&format!("IconKey = @\"{KEY}\"")));
        assert!(code.contains(&format!("ChangedSuffix = @\"{CHANGED_SUFFIX}\"")));
    }

    #[test]
    fn stores_and_clears_the_icon() {
        // An absolute path is a domain whose file is that path (plus `.plist`): the
        // test's preferences live in a temporary folder, not ~/Library/Preferences.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("io.github.dorianclay.opentransorma.test");
        let domain = path.to_str().unwrap();
        assert_eq!(stored(domain), None);
        let png = image(&red()).unwrap();
        publish(domain, Some(&png)).unwrap();
        assert!(path.with_extension("test.plist").exists());
        assert_eq!(stored(domain), Some(png));
        publish(domain, None).unwrap();
        assert_eq!(stored(domain), None);
    }

    /// build.rs built the plug-in: universal, a valid Info.plist, signed.
    #[test]
    fn the_plug_in_is_built() {
        use std::path::PathBuf;
        use std::process::Command;

        let bundle = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("gen/docktile/OpenTransormaDockTile.docktileplugin");
        let contents = bundle.join("Contents");
        let archs = Command::new("lipo")
            .arg("-archs")
            .arg(contents.join("MacOS/OpenTransormaDockTile"))
            .output()
            .unwrap();
        let archs = String::from_utf8(archs.stdout).unwrap();
        assert!(
            archs.contains("arm64") && archs.contains("x86_64"),
            "{archs}"
        );
        let plist = contents.join("Info.plist");
        assert!(
            Command::new("plutil")
                .arg("-lint")
                .arg(&plist)
                .status()
                .unwrap()
                .success()
        );
        let info = std::fs::read_to_string(&plist).unwrap();
        assert!(info.contains("<string>OpenTransormaDockTilePlugIn</string>"));
        assert!(info.contains(env!("CARGO_PKG_VERSION")));
        assert!(
            Command::new("codesign")
                .args(["--verify", "--strict"])
                .arg(&bundle)
                .status()
                .unwrap()
                .success()
        );
    }
}
