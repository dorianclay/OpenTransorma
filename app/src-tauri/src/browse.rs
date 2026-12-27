//! Browse views and entity pages (docs/spec/browse.md): thin commands over
//! `opentransorma_core::browse`, run on the Library thread.

use std::sync::Arc;

use opentransorma_core::browse::{
    self, AlbumView, ArtistView, Entity, EntityInfo, Grid, Home, SongView, Tagged, TaggedView, Tile,
};
use opentransorma_core::library::songs::SongRow;
use opentransorma_core::library::{Library, LibraryError};
use opentransorma_core::queue::{QueueController, QueueSong, QueueSource, SongId};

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

/// Appends or inserts the Songs of an Album, Artist, Genre or Style, in the order its
/// page shows. Returns how many there were.
async fn queue_page(
    source: QueueSource,
    state: Shared<'_>,
    queue: impl FnOnce(&mut QueueController, Vec<QueueSong>) + Send + 'static,
) -> Result<usize, String> {
    let songs = page_songs(source, &state).await?;
    let count = songs.len();
    with_queue(Arc::clone(&state), move |_, q| {
        queue(q, songs);
        Ok(())
    })
    .await?;
    Ok(count)
}

async fn page_songs(source: QueueSource, state: &Shared<'_>) -> Result<Vec<QueueSong>, String> {
    read(state, move |l| browse::queue_songs(l, &source))
        .await?
        .ok_or_else(|| "only an album, artist, genre or style can be queued from here".into())
}

/// **Add to Queue** on an Album, Artist, Genre or Style: appends its Songs to the end of
/// the Queue without replacing it. Returns how many Songs were added.
#[tauri::command]
pub async fn browse_add_to_queue(source: QueueSource, state: Shared<'_>) -> Result<usize, String> {
    queue_page(source, state, QueueController::add_to_queue).await
}

/// **Play next** on an Album, Artist, Genre or Style: puts its Songs right after the
/// current one. Returns how many Songs were added.
#[tauri::command]
pub async fn browse_play_next(source: QueueSource, state: Shared<'_>) -> Result<usize, String> {
    queue_page(source, state, QueueController::play_next).await
}

/// What a named Album, Artist, Genre or Style plays (its key), or `None` if no Song is
/// on it any more.
#[tauri::command]
pub async fn browse_resolve(
    entity: Entity,
    state: Shared<'_>,
) -> Result<Option<QueueSource>, String> {
    read(&state, move |l| browse::resolve(l, &entity)).await
}

/// The ids of its Songs, in the order its page shows them.
#[tauri::command]
pub async fn browse_song_ids(
    source: QueueSource,
    state: Shared<'_>,
) -> Result<Vec<SongId>, String> {
    let songs = page_songs(source, &state).await?;
    Ok(songs.into_iter().map(|s| s.song).collect())
}

/// **Info** on an Album, Artist, Genre or Style.
#[tauri::command]
pub async fn browse_info(
    source: QueueSource,
    state: Shared<'_>,
) -> Result<Option<EntityInfo>, String> {
    read(&state, move |l| browse::info(l, &source)).await
}
