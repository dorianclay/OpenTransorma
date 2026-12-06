//! Browse views and entity pages (docs/spec/browse.md): thin commands over
//! `opentransorma_core::browse`, run on the Library thread.

use std::sync::Arc;

use opentransorma_core::browse::{
    self, AlbumView, ArtistView, Grid, Home, SongView, Tagged, TaggedView, Tile,
};
use opentransorma_core::library::songs::SongRow;
use opentransorma_core::library::{Library, LibraryError};
use opentransorma_core::queue::{QueueSource, SongId};

use crate::{QueueView, Shared, blocking, err, with_queue};

/// Runs `f` on the open Library, off the UI thread.
async fn read<R: Send + 'static>(
    state: &Shared<'_>,
    f: impl FnOnce(&Library) -> Result<R, LibraryError> + Send + 'static,
) -> Result<R, String> {
    let library = state.library.clone();
    blocking(move || library.with_library(move |l| Ok(f(l)?)).map_err(err)).await
}

#[tauri::command]
pub async fn browse_home(state: Shared<'_>) -> Result<Home, String> {
    read(&state, browse::home).await
}

/// How many tiles a grid (Artists, Albums, Genres, Styles) has.
#[tauri::command]
pub async fn browse_count(grid: Grid, state: Shared<'_>) -> Result<usize, String> {
    read(&state, move |l| browse::grid_count(l, grid)).await
}

#[tauri::command]
pub async fn browse_page(
    grid: Grid,
    offset: usize,
    limit: usize,
    state: Shared<'_>,
) -> Result<Vec<Tile>, String> {
    read(&state, move |l| browse::grid_page(l, grid, offset, limit)).await
}

#[tauri::command]
pub async fn artist_view(name: String, state: Shared<'_>) -> Result<Option<ArtistView>, String> {
    read(&state, move |l| browse::artist(l, &name)).await
}

#[tauri::command]
pub async fn album_view(
    artist: String,
    title: String,
    state: Shared<'_>,
) -> Result<Option<AlbumView>, String> {
    read(&state, move |l| browse::album(l, &artist, &title)).await
}

/// A Genre's or Style's page.
#[tauri::command]
pub async fn tagged_view(
    kind: Tagged,
    name: String,
    state: Shared<'_>,
) -> Result<Option<TaggedView>, String> {
    read(&state, move |l| browse::tagged(l, kind, &name)).await
}

/// A page of a Genre's or Style's Songs (by key).
#[tauri::command]
pub async fn tagged_songs(
    kind: Tagged,
    key: String,
    offset: usize,
    limit: usize,
    state: Shared<'_>,
) -> Result<Vec<SongRow>, String> {
    read(&state, move |l| {
        browse::tagged_songs(l, kind, &key, offset, limit)
    })
    .await
}

#[tauri::command]
pub async fn song_view(id: SongId, state: Shared<'_>) -> Result<Option<SongView>, String> {
    read(&state, move |l| browse::song(l, id)).await
}

/// **Play** (from `start`, in the order the page shows) or **Shuffle play** on an
/// Album, Artist, Genre or Style page. Started from an Album, album gain applies.
#[tauri::command]
pub async fn browse_play(
    source: QueueSource,
    start: usize,
    shuffle: bool,
    state: Shared<'_>,
) -> Result<QueueView, String> {
    let from = source.clone();
    let songs = read(&state, move |l| browse::queue_songs(l, &from))
        .await?
        .ok_or("only an album, artist, genre or style can be played from here")?;
    with_queue(Arc::clone(&state), move |_, q| {
        if shuffle {
            q.shuffle_play(songs, source);
        } else {
            q.play(songs, start, source);
        }
        Ok(())
    })
    .await
}

/// **Add to Queue** on an Album, Artist, Genre or Style page: appends the page's
/// Songs, in the order it shows, to the end of the Queue without replacing it.
/// Returns how many Songs were added.
#[tauri::command]
pub async fn browse_add_to_queue(source: QueueSource, state: Shared<'_>) -> Result<usize, String> {
    let songs = read(&state, move |l| browse::queue_songs(l, &source))
        .await?
        .ok_or("only an album, artist, genre or style can be queued from here")?;
    let added = songs.len();
    with_queue(Arc::clone(&state), move |_, q| {
        q.add_to_queue(songs);
        Ok(())
    })
    .await?;
    Ok(added)
}
