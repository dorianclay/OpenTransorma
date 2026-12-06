//! The Housekeeping Crate (docs/spec/housekeeping-crate.md): thin commands over
//! `opentransorma_core::housekeeping`, run on the Library thread.
//!
//! Every change emits `crate-changed` so the Crate tab (and its badge) reads again;
//! changes that touch Playlists also emit `playlists-changed`. Changes to a read-only
//! Library fail with the core's "open read-only" error.

use std::path::PathBuf;

use opentransorma_core::facets::Facet;
use opentransorma_core::housekeeping::{
    self, CrateError, ItemKind, ItemPage, Overview, PlaylistReimport, Show, SplitScope,
};
use opentransorma_core::library::Library;
use opentransorma_core::queue::SongId;
use opentransorma_core::recordings::LinkUndo;
use opentransorma_core::versions::VersionUndo;
use tauri::{AppHandle, Emitter};

use crate::session::LibraryHandle;
use crate::{Shared, blocking, err};

/// Runs `f` on the open Library, off the UI thread.
async fn read<R: Send + 'static>(
    library: LibraryHandle,
    f: impl FnOnce(&Library) -> Result<R, CrateError> + Send + 'static,
) -> Result<R, String> {
    blocking(move || {
        library
            .with_library(move |l| Ok(f(l)))
            .map_err(err)?
            .map_err(err)
    })
    .await
}

/// [`read`], then tells the UI that the Crate (and, if `playlists`, the Playlists)
/// changed.
async fn change<R: Send + 'static>(
    app: AppHandle,
    library: LibraryHandle,
    playlists: bool,
    f: impl FnOnce(&Library) -> Result<R, CrateError> + Send + 'static,
) -> Result<R, String> {
    let result = read(library, f).await?;
    let _ = app.emit("crate-changed", ());
    if playlists {
        let _ = app.emit("playlists-changed", ());
    }
    Ok(result)
}

/// A Facet by name (`artist`, `album_artist`, `genre`, `style`).
fn facet(name: &str) -> Result<Facet, String> {
    Facet::ALL
        .into_iter()
        .find(|f| f.as_str() == name)
        .ok_or_else(|| format!("unknown facet {name:?}"))
}

/// Section and kind counts, and the badge.
#[tauri::command]
pub async fn crate_overview(state: Shared<'_>) -> Result<Overview, String> {
    read(state.library.clone(), housekeeping::overview).await
}

/// A page of one kind's items, active or dismissed.
#[tauri::command]
pub async fn crate_items(
    kind: ItemKind,
    show: Show,
    offset: usize,
    limit: usize,
    state: Shared<'_>,
) -> Result<ItemPage, String> {
    read(state.library.clone(), move |l| {
        housekeeping::items(l, kind, show, offset, limit)
    })
    .await
}

#[tauri::command]
pub async fn crate_dismiss(
    kind: ItemKind,
    subjects: Vec<String>,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), false, move |l| {
        subjects
            .iter()
            .try_for_each(|s| housekeeping::dismiss(l, kind, s))
    })
    .await
}

#[tauri::command]
pub async fn crate_undismiss(
    kind: ItemKind,
    subjects: Vec<String>,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), false, move |l| {
        for s in &subjects {
            housekeeping::undismiss(l, kind, s)?;
        }
        Ok(())
    })
    .await
}

/// **Mark reviewed** for `songs`, or every New Song when `songs` is `None`.
#[tauri::command]
pub async fn crate_mark_reviewed(
    songs: Option<Vec<SongId>>,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<usize, String> {
    change(app, state.library.clone(), false, move |l| match songs {
        Some(songs) => housekeeping::mark_reviewed(l, &songs),
        None => housekeeping::mark_all_reviewed(l),
    })
    .await
}

/// **Relink…** a Missing Song to a file the user picked. Its Tags are read again.
#[tauri::command]
pub async fn crate_relink(
    song: SongId,
    path: PathBuf,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    let device = state.data.device().map_err(err)?.device_id;
    let library = state.library.clone();
    change(app, library.clone(), true, move |l| {
        housekeeping::relink(l, song, &path, device)
    })
    .await?;
    let _ = library.rescan();
    Ok(())
}

/// **Swap in** another Song of the same Recording for a Missing one.
#[tauri::command]
pub async fn crate_swap_in(
    song: SongId,
    replacement: SongId,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<usize, String> {
    change(app, state.library.clone(), true, move |l| {
        housekeeping::swap_in(l, song, replacement)
    })
    .await
}

/// **Remove** Missing Songs from the Library.
#[tauri::command]
pub async fn crate_remove(
    songs: Vec<SongId>,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<usize, String> {
    change(app, state.library.clone(), true, move |l| {
        housekeeping::remove_missing(l, &songs)
    })
    .await
}

/// **Pick the right match** for a file that matched several Songs.
#[tauri::command]
pub async fn crate_pick_match(
    rel_path: String,
    song: SongId,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    let device = state.data.device().map_err(err)?.device_id;
    let library = state.library.clone();
    change(app, library.clone(), true, move |l| {
        housekeeping::pick_match(l, &rel_path, song, device)
    })
    .await?;
    let _ = library.rescan();
    Ok(())
}

/// [`change`] for a Recording or version decision: Song pages (other copies, Appears
/// on, other versions) read again too, through `songs-changed` naming the pair.
async fn decide<R: Send + 'static>(
    app: AppHandle,
    library: LibraryHandle,
    songs: [SongId; 2],
    f: impl FnOnce(&Library) -> Result<R, CrateError> + Send + 'static,
) -> Result<R, String> {
    let result = change(app.clone(), library, false, f).await?;
    let _ = app.emit("songs-changed", SongsChanged { songs, covers: [] });
    Ok(result)
}

/// The `songs-changed` payload after a Recording or version decision: the two Songs;
/// no artwork changed.
#[derive(Clone, serde::Serialize)]
struct SongsChanged {
    songs: [SongId; 2],
    covers: [SongId; 0],
}

/// **Accept link**. Returns what **Undo** takes.
#[tauri::command]
pub async fn crate_accept_link(
    song: SongId,
    other: SongId,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<LinkUndo, String> {
    decide(app, state.library.clone(), [song, other], move |l| {
        housekeeping::accept_link(l, song, other)
    })
    .await
}

/// **Reject link**. Returns what **Undo** takes.
#[tauri::command]
pub async fn crate_reject_link(
    song: SongId,
    other: SongId,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<LinkUndo, String> {
    decide(app, state.library.clone(), [song, other], move |l| {
        housekeeping::reject_link(l, song, other)
    })
    .await
}

/// **Unlink** another copy on a Song page: the two Songs are different Recordings.
/// Returns what **Undo** takes.
#[tauri::command]
pub async fn recording_unlink(
    song: SongId,
    other: SongId,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<LinkUndo, String> {
    decide(app, state.library.clone(), [song, other], move |l| {
        housekeeping::reject_link(l, song, other)
    })
    .await
}

/// **Undo** an Accept link, Reject link or Unlink.
#[tauri::command]
pub async fn recording_undo(
    undo: LinkUndo,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    let songs = [undo.song, undo.other];
    decide(app, state.library.clone(), songs, move |l| {
        housekeeping::undo_link(l, &undo)
    })
    .await
}

/// **Accept** a version-link suggestion, or **Link a version…** on a Song page.
/// Returns what **Undo** takes.
#[tauri::command]
pub async fn version_link(
    song: SongId,
    other: SongId,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<VersionUndo, String> {
    decide(app, state.library.clone(), [song, other], move |l| {
        housekeeping::accept_version(l, song, other)
    })
    .await
}

/// **Reject** a version-link suggestion, or **Unlink** a version on a Song page.
/// Returns what **Undo** takes.
#[tauri::command]
pub async fn version_unlink(
    song: SongId,
    other: SongId,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<VersionUndo, String> {
    decide(app, state.library.clone(), [song, other], move |l| {
        housekeeping::reject_version(l, song, other)
    })
    .await
}

/// **Undo** a version decision.
#[tauri::command]
pub async fn version_undo(
    undo: VersionUndo,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    let songs = [undo.song, undo.other];
    decide(app, state.library.clone(), songs, move |l| {
        housekeeping::undo_version(l, &undo)
    })
    .await
}

/// **Re-import** a changed playlist file into its Playlist.
#[tauri::command]
pub async fn crate_reimport_playlist(
    rel_path: String,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<PlaylistReimport, String> {
    change(app, state.library.clone(), true, move |l| {
        housekeeping::reimport_playlist(l, &rel_path)
    })
    .await
}

/// **Keep mine** for a changed playlist file.
#[tauri::command]
pub async fn crate_keep_my_playlist(
    rel_path: String,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), false, move |l| {
        housekeeping::keep_my_playlist(l, &rel_path)
    })
    .await
}

/// **Split on this**: `joiner` becomes a Separator of the field feeding `facet`.
#[tauri::command]
pub async fn crate_split_on(
    facet: String,
    joiner: String,
    scope: SplitScope,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    let facet = self::facet(&facet)?;
    change(app, state.library.clone(), false, move |l| {
        housekeeping::split_on(l, facet, &joiner, scope)
    })
    .await
}

/// **Never split**: `value` becomes a Split Exception.
#[tauri::command]
pub async fn crate_never_split(
    facet: String,
    value: String,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    let facet = self::facet(&facet)?;
    change(app, state.library.clone(), false, move |l| {
        housekeeping::never_split(l, facet, &value)
    })
    .await
}

/// The Songs a spelling-variant item covers, for **Pick the spelling to keep**.
#[tauri::command]
pub async fn crate_variant_songs(
    subject: String,
    state: Shared<'_>,
) -> Result<Vec<SongId>, String> {
    read(state.library.clone(), move |l| {
        housekeeping::variant_songs(l, &subject)
    })
    .await
}

#[tauri::command]
pub async fn crate_gap_checklist(state: Shared<'_>) -> Result<Vec<String>, String> {
    read(state.library.clone(), housekeeping::gap_checklist).await
}

#[tauri::command]
pub async fn crate_set_gap_checklist(
    fields: Vec<String>,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), false, move |l| {
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        housekeeping::set_gap_checklist(l, &fields)
    })
    .await
}

/// **Find…** for a playlist entry that matched no Song: `song` goes into its Playlist
/// where the entry stood. Returns the position.
#[tauri::command]
pub async fn crate_find_entry(
    subject: String,
    song: SongId,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<usize, String> {
    change(app, state.library.clone(), true, move |l| {
        housekeeping::find_unmatched_entry(l, &subject, song)
    })
    .await
}

/// **Remove entry**: forgets a playlist entry that matched no Song.
#[tauri::command]
pub async fn crate_remove_entry(
    subject: String,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), false, move |l| {
        housekeeping::remove_unmatched_entry(l, &subject)
    })
    .await
}

/// **Add to Housekeeping Crate…**: Songs the user wants to come back to, with a note.
#[tauri::command]
pub async fn crate_add_by_hand(
    songs: Vec<SongId>,
    note: String,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<usize, String> {
    change(app, state.library.clone(), false, move |l| {
        housekeeping::add_by_hand(l, &songs, &note)
    })
    .await
}

/// **Edit note** of a Song added by hand.
#[tauri::command]
pub async fn crate_set_note(
    song: SongId,
    note: String,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    change(app, state.library.clone(), false, move |l| {
        housekeeping::set_note(l, song, &note)
    })
    .await
}

/// **Done** for Songs added by hand.
#[tauri::command]
pub async fn crate_done(
    songs: Vec<SongId>,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<usize, String> {
    change(app, state.library.clone(), false, move |l| {
        housekeeping::done_by_hand(l, &songs)
    })
    .await
}
