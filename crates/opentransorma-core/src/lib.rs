//! OpenTransorma core: the music library and playback engine, independent of any UI.
//!
//! The Tauri app in `app/src-tauri` is a thin shell over this crate. Nothing here may
//! depend on Tauri (see docs/adr/0001-rust-core-tauri-react.md).

pub mod app_data;
pub mod audio_key;
pub mod browse;
pub mod convert;
pub mod facets;
pub mod fold;
pub mod housekeeping;
pub mod import;
pub mod lastfm;
pub mod library;
pub mod lookup;
pub mod loudness;
pub mod now_playing;
pub mod playback;
pub mod playlists;
pub mod plays;
pub mod queue;
pub mod recordings;
pub mod scan;
pub mod search;
pub mod tag_editor;
pub mod tags;
pub mod versions;
pub mod waveform;

/// The core crate's version.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_matches_manifest() {
        assert_eq!(super::version(), "0.2.0");
    }
}
