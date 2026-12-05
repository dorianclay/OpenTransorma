//! This device's playback settings, kept in `device.json` under `"audio"`.

use serde::{Deserialize, Serialize};

use super::{EqSettings, Player};
use crate::app_data::{AppData, AppDataError};

const KEY: &str = "audio";

/// Normalization, EQ and volume, per device. Missing fields take their defaults:
/// normalization on, EQ on and flat, full volume. (The limiter is always on.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AudioSettings {
    pub normalization: bool,
    pub eq: EqSettings,
    /// 0.0 to 1.0, linear.
    pub volume: f32,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            normalization: true,
            eq: EqSettings::default(),
            volume: 1.0,
        }
    }
}

impl AudioSettings {
    /// This device's settings, or the defaults when none are saved (or they can't be
    /// understood, e.g. written by a much newer app).
    pub fn load(app: &AppData) -> Result<Self, AppDataError> {
        Ok(app.device_setting(KEY)?.unwrap_or_default())
    }

    pub fn save(&self, app: &AppData) -> Result<(), AppDataError> {
        app.set_device_setting(KEY, self)
    }

    /// Hands the settings to `player`.
    pub fn apply(&self, player: &dyn Player) {
        player.set_normalization(self.normalization);
        player.set_eq(&self.eq);
        player.set_volume(self.volume.clamp(0.0, 1.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_normalization_on_and_a_flat_eq() {
        let dir = tempfile::tempdir().unwrap();
        let app = AppData::at(dir.path());
        let settings = AudioSettings::load(&app).unwrap();
        assert!(settings.normalization);
        assert!(settings.eq.enabled);
        assert_eq!(settings.eq.gains_db, [0.0; super::super::EQ_BANDS]);
        assert_eq!(settings.volume, 1.0);
    }

    #[test]
    fn keeps_the_volume() {
        let dir = tempfile::tempdir().unwrap();
        let app = AppData::at(dir.path());
        let settings = AudioSettings {
            volume: 0.4,
            ..AudioSettings::default()
        };
        settings.save(&app).unwrap();
        assert_eq!(AudioSettings::load(&app).unwrap().volume, 0.4);
    }

    #[test]
    fn saves_per_device_and_keeps_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let app = AppData::at(dir.path());
        let id = app.device().unwrap().device_id;
        std::fs::write(
            dir.path().join("device.json"),
            format!(r#"{{"device_id":"{id}","theme":"dark"}}"#),
        )
        .unwrap();

        let mut settings = AudioSettings {
            normalization: false,
            ..AudioSettings::default()
        };
        settings.eq.gains_db[0] = 4.5;
        settings.save(&app).unwrap();

        assert_eq!(AudioSettings::load(&app).unwrap(), settings);
        let device = app.device().unwrap();
        assert_eq!(device.device_id, id, "same device");
        assert_eq!(device.settings["theme"], "dark", "other settings kept");
    }
}
