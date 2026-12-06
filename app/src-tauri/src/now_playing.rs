//! Commands for the right sidebar's now-playing panel: a Song's details and its
//! embedded artwork.

use std::sync::Arc;

use opentransorma_core::library::songs::SongLocation;
use opentransorma_core::now_playing::{self, Artwork, SongDetails};
use opentransorma_core::queue::SongId;
use tauri::ipc::Response;

use crate::song_files::SongLookup;
use crate::{Shared, blocking, err};

/// A Song's Artists, Album, Genres, Styles and Tags; `None` if it isn't in the Library.
#[tauri::command]
pub async fn song_details(id: SongId, state: Shared<'_>) -> Result<Option<SongDetails>, String> {
    let library = state.library.clone();
    blocking(move || {
        library
            .with_library(move |library| Ok(now_playing::song_details(library, id)?))
            .map_err(err)
    })
    .await
}

/// The artwork embedded in a Song's file, as raw image bytes; empty when there is none
/// or the file isn't on this device.
#[tauri::command]
pub async fn song_artwork(id: SongId, state: Shared<'_>) -> Result<Response, String> {
    let state = Arc::clone(&state);
    blocking(move || {
        let data = artwork(&state.library, id)
            .map(|artwork| artwork.data)
            .unwrap_or_default();
        Ok(Response::new(data))
    })
    .await
}

/// The artwork embedded in a Song's file, if it has some and its file may be read.
pub fn artwork(library: &dyn SongLookup, id: SongId) -> Option<Artwork> {
    library
        .locate(id)
        .filter(|(_, location)| artwork_readable(location))
        .and_then(|(path, _)| now_playing::embedded_artwork(&path))
}

/// Whether artwork can be read from a Song's file. A Cloud-only file isn't, since
/// reading it would download it, and only playing may do that without asking.
fn artwork_readable(location: &SongLocation) -> bool {
    location.status == "present" && !location.cloud_only
}

#[cfg(test)]
mod tests {
    use super::*;

    fn location(status: &str, cloud_only: bool) -> SongLocation {
        SongLocation {
            rel_path: "a.flac".into(),
            status: status.into(),
            cloud_only,
        }
    }

    #[test]
    fn artwork_is_never_read_from_cloud_only_or_missing_files() {
        assert!(artwork_readable(&location("present", false)));
        assert!(!artwork_readable(&location("present", true)));
        assert!(!artwork_readable(&location("missing", false)));
    }
}
