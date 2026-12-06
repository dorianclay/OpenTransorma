//! Playlists and Playlist folders (docs/spec/playlists.md): thin commands over
//! `opentransorma_core::playlists`, run on the Library thread.
//!
//! Every change emits `playlists-changed` so the sidebar and an open Playlist page read
//! again. Changes to a read-only Library fail with the core's "open read-only" error.

use std::path::PathBuf;
use std::sync::Arc;

use opentransorma_core::library::Library;
use opentransorma_core::playlists::{
    self, AddOutcome, Deleted, Duplicates, FolderDeletion, FolderId, Node, PlaylistError,
    PlaylistId, PlaylistView, Sort,
};
use opentransorma_core::queue::{QueueSong, QueueSource, SongId};
use tauri::{AppHandle, Emitter};

use crate::session::LibraryHandle;
use crate::{QueueView, Shared, blocking, err, with_queue};

/// Runs `f` on the open Library, off the UI thread.
async fn read<R: Send + 'static>(
    library: LibraryHandle,
    f: impl FnOnce(&Library) -> Result<R, PlaylistError> + Send + 'static,
) -> Result<R, String> {
    blocking(move || {
        library
            .with_library(move |l| Ok(f(l)))
            .map_err(err)?
            .map_err(err)
    })
    .await
}

/// [`read`], then tells the UI that Playlists changed.
async fn change<R: Send + 'static>(
    app: AppHandle,
    library: LibraryHandle,
    f: impl FnOnce(&Library) -> Result<R, PlaylistError> + Send + 'static,
) -> Result<R, String> {
    let result = read(library, f).await?;
    let _ = app.emit("playlists-changed", ());
    Ok(result)
}

#[tauri::command]
pub async fn playlist_tree(state: Shared<'_>) -> Result<Vec<Node>, String> {
    read(state.library.clone(), playlists::tree).await
}

#[tauri::command]
pub async fn playlist_view(
    id: PlaylistId,
    sort: Option<Sort>,
    state: Shared<'_>,
) -> Result<PlaylistView, String> {
    read(state.library.clone(), move |l| {
        playlists::playlist(l, id, sort)
    })
    .await
}

/// **New Playlist**, empty or holding `songs` (a selection).
#[tauri::command]
pub async fn playlist_create(
    folder: Option<FolderId>,
    name: String,
    songs: Vec<SongId>,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<PlaylistId, String> {
    change(app, state.library.clone(), move |l| {
        playlists::create_playlist(l, folder, &name, &songs)
    })
    .await
}

#[tauri::command]
pub async fn playlist_create_folder(
    parent: Option<FolderId>,
    name: String,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<FolderId, String> {
    change(app, state.library.clone(), move |l| {
        playlists::create_folder(l, parent, &name)
    })
    .await
}

#[tauri::command]
pub async fn playlist_rename(
    id: PlaylistId,
    name: String,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), move |l| {
        playlists::rename_playlist(l, id, &name)
    })
    .await
}

#[tauri::command]
pub async fn playlist_rename_folder(
    id: FolderId,
    name: String,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), move |l| {
        playlists::rename_folder(l, id, &name)
    })
    .await
}

#[tauri::command]
pub async fn playlist_move(
    id: PlaylistId,
    folder: Option<FolderId>,
    index: usize,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), move |l| {
        playlists::move_playlist(l, id, folder, index)
    })
    .await
}

#[tauri::command]
pub async fn playlist_move_folder(
    id: FolderId,
    parent: Option<FolderId>,
    index: usize,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), move |l| {
        playlists::move_folder(l, id, parent, index)
    })
    .await
}

/// Add to Playlist / drop onto a Playlist. With `ask`, nothing is added if some Songs
/// are already there: the UI asks "Add anyway / Skip" and calls again.
#[tauri::command]
pub async fn playlist_add(
    id: PlaylistId,
    songs: Vec<SongId>,
    duplicates: Duplicates,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<AddOutcome, String> {
    change(app, state.library.clone(), move |l| {
        playlists::add_songs(l, id, &songs, duplicates)
    })
    .await
}

#[tauri::command]
pub async fn playlist_remove_entries(
    id: PlaylistId,
    positions: Vec<usize>,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), move |l| {
        playlists::remove_entries(l, id, &positions)
    })
    .await
}

#[tauri::command]
pub async fn playlist_move_entries(
    id: PlaylistId,
    positions: Vec<usize>,
    before: usize,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), move |l| {
        playlists::move_entries(l, id, &positions, before)
    })
    .await
}

#[tauri::command]
pub async fn playlist_apply_order(
    id: PlaylistId,
    sort: Sort,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), move |l| {
        playlists::apply_order(l, id, sort)
    })
    .await
}

#[tauri::command]
pub async fn playlist_restore_order(
    id: PlaylistId,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), move |l| {
        playlists::restore_order(l, id)
    })
    .await
}

/// Deletes a Playlist; the result is handed back to [`playlist_undo_delete`] by the
/// Undo toast.
#[tauri::command]
pub async fn playlist_delete(
    id: PlaylistId,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<Deleted, String> {
    change(app, state.library.clone(), move |l| {
        playlists::delete_playlist(l, id)
    })
    .await
}

#[tauri::command]
pub async fn playlist_delete_folder(
    id: FolderId,
    how: FolderDeletion,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<Deleted, String> {
    change(app, state.library.clone(), move |l| {
        playlists::delete_folder(l, id, how)
    })
    .await
}

#[tauri::command]
pub async fn playlist_undo_delete(
    deleted: Deleted,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), move |l| {
        playlists::undo_delete(l, &deleted)
    })
    .await
}

async fn play(
    state: Shared<'_>,
    songs: Vec<QueueSong>,
    start: usize,
    shuffle: bool,
    source: QueueSource,
) -> Result<QueueView, String> {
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

/// **Play** (from `start`, in the order shown) or **Shuffle play** on a Playlist.
#[tauri::command]
pub async fn playlist_play(
    id: PlaylistId,
    sort: Option<Sort>,
    start: usize,
    shuffle: bool,
    state: Shared<'_>,
) -> Result<QueueView, String> {
    let songs = read(state.library.clone(), move |l| {
        playlists::queue_songs(l, id, sort)
    })
    .await?;
    play(
        state,
        songs,
        start,
        shuffle,
        QueueSource::Playlist { id: id.0 },
    )
    .await
}

/// **Play** or **Shuffle play** on a folder: every Playlist inside, each Song once.
#[tauri::command]
pub async fn playlist_play_folder(
    id: FolderId,
    shuffle: bool,
    state: Shared<'_>,
) -> Result<QueueView, String> {
    let songs = read(state.library.clone(), move |l| {
        playlists::folder_queue_songs(l, id)
    })
    .await?;
    play(
        state,
        songs,
        0,
        shuffle,
        QueueSource::PlaylistFolder { id: id.0 },
    )
    .await
}

/// **Save Queue as Playlist**: every entry the Queue shows, in order.
#[tauri::command]
pub async fn playlist_from_queue(
    name: String,
    folder: Option<FolderId>,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<PlaylistId, String> {
    let songs: Vec<SongId> = {
        let guard = state.queue.lock().unwrap();
        let controller = guard.as_ref().ok_or("no library is open")?;
        controller
            .queue()
            .entries()
            .iter()
            .map(|e| e.song)
            .collect()
    };
    change(app, state.library.clone(), move |l| {
        playlists::create_playlist(l, folder, &name, &songs)
    })
    .await
}

#[tauri::command]
pub async fn playlist_export(
    id: PlaylistId,
    path: PathBuf,
    state: Shared<'_>,
) -> Result<(), String> {
    read(state.library.clone(), move |l| {
        playlists::export_playlist(l, id, &path)
    })
    .await
}

/// **One file per Playlist** into a new folder inside `dir`; returns that folder.
#[tauri::command]
pub async fn playlist_export_folder(
    id: FolderId,
    dir: PathBuf,
    state: Shared<'_>,
) -> Result<PathBuf, String> {
    read(state.library.clone(), move |l| {
        playlists::export_folder_files(l, id, &dir)
    })
    .await
}

/// **One combined playlist** of everything inside a folder.
#[tauri::command]
pub async fn playlist_export_folder_combined(
    id: FolderId,
    path: PathBuf,
    keep_duplicates: bool,
    state: Shared<'_>,
) -> Result<(), String> {
    read(state.library.clone(), move |l| {
        playlists::export_folder_combined(l, id, &path, keep_duplicates)
    })
    .await
}
