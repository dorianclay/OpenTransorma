//! Artwork for the Playlists tab's cards: a thin command over
//! `opentransorma_core::playlists::covers`, run on the Library thread.

use opentransorma_core::playlists::PlaylistId;
use opentransorma_core::playlists::covers::{self, PlaylistCovers};

use crate::{Shared, blocking, err};

/// The cover Songs of these Playlists (the cards in view), for their collages.
#[tauri::command]
pub async fn playlist_covers(
    ids: Vec<PlaylistId>,
    state: Shared<'_>,
) -> Result<Vec<PlaylistCovers>, String> {
    let library = state.library.clone();
    blocking(move || {
        library
            .with_library(move |l| Ok(covers::playlist_covers(l, &ids)))
            .map_err(err)?
            .map_err(err)
    })
    .await
}
