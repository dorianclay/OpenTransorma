//! Windows (System Media Transport Controls: media keys, the volume flyout, the lock
//! screen) and Linux (MPRIS over D-Bus, through zbus), through `souvlaki`.
//!
//! The controls are made and used on the `media-controls` thread only. Artwork is
//! handed over as a file, written to `<app cache>/now-playing`.

use std::path::{Path, PathBuf};

use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};
use tauri::{AppHandle, Manager};

use super::{Backend, Command, Commands, Cover, Playback, SEEK_STEP, State, Update};

pub struct Controls {
    controls: MediaControls,
    /// Where cover files go.
    covers: Option<PathBuf>,
    #[cfg(windows)]
    app: AppHandle,
}

impl Controls {
    /// The OS media controls, or `None` (logged) when they can't be had.
    pub fn open(app: &AppHandle, commands: Commands) -> Option<Self> {
        match Self::try_open(app, commands) {
            Ok(controls) => Some(controls),
            Err(e) => {
                log::warn!("no OS media controls: {e}");
                None
            }
        }
    }

    fn try_open(app: &AppHandle, commands: Commands) -> Result<Self, String> {
        #[cfg(windows)]
        let hwnd = {
            let window = app
                .get_webview_window("main")
                .ok_or("there is no main window")?;
            Some(window.hwnd().map_err(|e| e.to_string())?.0)
        };
        #[cfg(not(windows))]
        let hwnd = None;
        // souvlaki's D-Bus thread panics without a session bus: check for one first.
        #[cfg(target_os = "linux")]
        drop(zbus::blocking::Connection::session().map_err(|e| e.to_string())?);

        let config = PlatformConfig {
            display_name: "OpenTransorma",
            dbus_name: "opentransorma",
            hwnd,
        };
        let mut controls = MediaControls::new(config).map_err(|e| format!("{e:?}"))?;
        controls
            .attach(move |event| {
                if let Some(command) = command(event) {
                    commands.send(command);
                }
            })
            .map_err(|e| format!("{e:?}"))?;
        let covers = app
            .path()
            .app_cache_dir()
            .ok()
            .map(|dir| dir.join("now-playing"));
        Ok(Self {
            controls,
            covers,
            #[cfg(windows)]
            app: app.clone(),
        })
    }

    /// The cover's file, written if it isn't there yet; other covers are removed.
    fn cover_file(&self, cover: &Cover) -> Option<PathBuf> {
        let dir = self.covers.as_ref()?;
        let ext = match cover.mime_type.as_deref() {
            Some("image/png") => "png",
            Some("image/gif") => "gif",
            Some("image/bmp") => "bmp",
            _ => "jpg",
        };
        let name = format!("cover-{:016x}.{ext}", cover.hash);
        write_alone(dir, &name, &cover.data)
    }

    /// Windows keeps the last thumbnail until given another: without artwork, show the
    /// app's icon.
    #[cfg(windows)]
    fn no_cover_file(&self) -> Option<PathBuf> {
        let dir = self.covers.as_ref()?;
        let icon = self.app.default_window_icon()?;
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, icon.width(), icon.height());
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().ok()?;
            writer.write_image_data(icon.rgba()).ok()?;
        }
        write_alone(dir, "app-icon.png", &png)
    }

    #[cfg(not(windows))]
    fn no_cover_file(&self) -> Option<PathBuf> {
        None
    }
}

impl Backend for Controls {
    fn show(&mut self, update: &Update) {
        let result = match update {
            Update::Show { track, playback } => {
                let mut result = Ok(());
                if let Some(track) = track {
                    let file = match &track.cover {
                        Some(cover) => self.cover_file(cover),
                        None => self.no_cover_file(),
                    };
                    let url = file.as_deref().map(cover_url);
                    // Windows keeps fields it isn't given: give them all.
                    result = self.controls.set_metadata(MediaMetadata {
                        title: Some(&track.title),
                        artist: Some(track.artist.as_deref().unwrap_or_default()),
                        album: Some(track.album.as_deref().unwrap_or_default()),
                        cover_url: url.as_deref(),
                        duration: track.duration,
                    });
                }
                result.and_then(|()| self.controls.set_playback(playback_of(*playback)))
            }
            Update::Clear => {
                let url = self.no_cover_file().as_deref().map(cover_url);
                self.controls
                    .set_metadata(MediaMetadata {
                        title: Some(""),
                        artist: Some(""),
                        album: Some(""),
                        cover_url: url.as_deref(),
                        duration: None,
                    })
                    .and_then(|()| self.controls.set_playback(MediaPlayback::Stopped))
            }
        };
        if let Err(e) = result {
            log::warn!("couldn't update the OS media controls: {e:?}");
        }
    }
}

fn playback_of(playback: Playback) -> MediaPlayback {
    let progress = Some(MediaPosition(playback.position));
    match playback.state {
        State::Playing => MediaPlayback::Playing { progress },
        State::Paused => MediaPlayback::Paused { progress },
    }
}

/// The app's command for an OS media control event; `None` for those it ignores.
pub fn command(event: MediaControlEvent) -> Option<Command> {
    Some(match event {
        MediaControlEvent::Play => Command::Play,
        MediaControlEvent::Pause => Command::Pause,
        MediaControlEvent::Toggle => Command::Toggle,
        MediaControlEvent::Next => Command::Next,
        MediaControlEvent::Previous => Command::Previous,
        MediaControlEvent::Stop => Command::Stop,
        MediaControlEvent::Seek(direction) => Command::SeekBy {
            forward: direction == SeekDirection::Forward,
            by: SEEK_STEP,
        },
        MediaControlEvent::SeekBy(direction, by) => Command::SeekBy {
            forward: direction == SeekDirection::Forward,
            by,
        },
        MediaControlEvent::SetPosition(MediaPosition(to)) => Command::SeekTo(to),
        MediaControlEvent::Raise => Command::Raise,
        MediaControlEvent::Quit => Command::Quit,
        _ => return None,
    })
}

/// Writes `name` in `dir` unless it is there, and removes every other file there.
fn write_alone(dir: &Path, name: &str, data: &[u8]) -> Option<PathBuf> {
    let path = dir.join(name);
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.file_name() != name {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    if !path.exists() {
        let written = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, data));
        if let Err(e) = written {
            log::warn!("couldn't write the artwork for the OS media controls: {e}");
            return None;
        }
    }
    Some(path)
}

/// The URL souvlaki takes for a file: on Windows it strips `file://` and opens the rest
/// as a path; MPRIS wants a `file://` URI.
fn cover_url(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        format!("file://{path}")
    } else {
        format!("file://{}", uri_path(&path))
    }
}

/// `path` with everything but unreserved characters and `/` percent-encoded.
fn uri_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn os_events_become_the_apps_commands() {
        assert_eq!(command(MediaControlEvent::Toggle), Some(Command::Toggle));
        assert_eq!(command(MediaControlEvent::Stop), Some(Command::Stop));
        assert_eq!(
            command(MediaControlEvent::Seek(SeekDirection::Backward)),
            Some(Command::SeekBy {
                forward: false,
                by: SEEK_STEP
            })
        );
        assert_eq!(
            command(MediaControlEvent::SetPosition(MediaPosition(
                Duration::from_secs(42)
            ))),
            Some(Command::SeekTo(Duration::from_secs(42)))
        );
        assert_eq!(command(MediaControlEvent::SetVolume(0.5)), None);
        assert_eq!(command(MediaControlEvent::OpenUri("x".into())), None);
    }

    #[test]
    fn cover_paths_are_encoded_for_mpris() {
        assert_eq!(
            uri_path("/home/a b/.cache/cover-1.jpg"),
            "/home/a%20b/.cache/cover-1.jpg"
        );
        assert_eq!(uri_path("/é"), "/%C3%A9");
    }

    #[test]
    fn only_the_current_cover_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let first = write_alone(dir.path(), "a.jpg", b"a").unwrap();
        let second = write_alone(dir.path(), "b.jpg", b"b").unwrap();
        assert!(!first.exists());
        assert_eq!(std::fs::read(second).unwrap(), b"b");
    }
}
