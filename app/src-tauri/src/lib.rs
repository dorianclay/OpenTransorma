//! The Tauri shell: a thin layer over `opentransorma-core`.
//!
//! - The open Library lives on its own thread ([`session`]); commands talk to it
//!   through a [`LibraryHandle`] and never block the UI thread.
//! - The Queue ([`QueueController`]) drives the audio engine; player events are fed
//!   back to it, and its own events are forwarded to the UI as `queue-event`.
//! - Quitting saves the Queue, then publishes the Library and releases its lease.

mod app_icon;
mod browse;
mod diagnostics;
mod download;
mod housekeeping;
mod import;
mod lastfm;
mod lookup;
mod media_controls;
mod now_playing;
mod playlist_covers;
mod playlists;
mod reveal;
mod schedule;
mod search;
mod session;
mod sleep;
mod song_files;
mod tag_editor;
mod updates;
mod waveform;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use opentransorma_core::app_data::AppData;
use opentransorma_core::lastfm::now_playing::NowPlaying;
use opentransorma_core::library::songs::SongRow;
use opentransorma_core::playback::{
    AudioEngine, AudioSettings, OutputDevice, Player, PlayerEvent, PlayerStatus,
};
use opentransorma_core::plays::{Moment, PlayTracker};
use opentransorma_core::queue::{
    EntryId, QueueController, QueueEntry, QueueEvent, QueueSource, QueueStatus, QueueStore, Repeat,
    ShuffleRng, SongFiles, SongId,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State};

use session::{
    DivergenceAnswer, FolderListing, LeaseChoice, LibraryHandle, LibraryStatus, SessionEvent,
    SharedPlays,
};
use song_files::{LibraryPlayer, LibrarySongFiles, SongLookup};

type SharedQueue = Arc<Mutex<Option<QueueController>>>;

struct AppState {
    library: LibraryHandle,
    /// This device's app-data folder, for its settings.
    data: AppData,
    /// The engine itself, for volume, seeking and output devices.
    engine: Arc<dyn Player>,
    queue: SharedQueue,
    /// Set once quitting has started.
    quitting: AtomicBool,
    /// Set once the Library is closed and the app may exit.
    quit_done: AtomicBool,
}

type Shared<'a> = State<'a, Arc<AppState>>;

fn err(e: impl ToString) -> String {
    e.to_string()
}

/// Runs `f` off the UI thread.
async fn blocking<R: Send + 'static>(
    f: impl FnOnce() -> Result<R, String> + Send + 'static,
) -> Result<R, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(err)?
}

/// Reports the core crate's version, proving the UI ↔ core wiring.
#[tauri::command]
fn core_version() -> &'static str {
    opentransorma_core::version()
}

// ---- The Library -------------------------------------------------------------------

#[tauri::command]
fn library_status(state: Shared<'_>) -> LibraryStatus {
    state.library.status()
}

/// Opens the Library in a Root Folder, creating it if the folder holds none. Returns at
/// once; progress and prompts arrive as `library-status` events.
#[tauri::command]
fn open_library_folder(path: PathBuf, state: Shared<'_>) -> Result<(), String> {
    state.library.open_folder(path).map_err(err)
}

#[tauri::command]
fn answer_lease(choice: LeaseChoice, state: Shared<'_>) -> Result<(), String> {
    state.library.answer_lease(choice).map_err(err)
}

#[tauri::command]
fn answer_divergence(answer: DivergenceAnswer, state: Shared<'_>) -> Result<(), String> {
    state.library.answer_divergence(answer).map_err(err)
}

#[tauri::command]
fn rescan(state: Shared<'_>) -> Result<(), String> {
    state.library.rescan().map_err(err)
}

/// A folder of the Files view (root-relative, `""` for the Root Folder).
#[tauri::command]
async fn folder_listing(folder: String, state: Shared<'_>) -> Result<FolderListing, String> {
    let library = state.library.clone();
    blocking(move || library.folder_listing(folder).map_err(err)).await
}

#[tauri::command]
async fn folder_page(
    folder: String,
    offset: usize,
    limit: usize,
    state: Shared<'_>,
) -> Result<Vec<SongRow>, String> {
    let library = state.library.clone();
    blocking(move || library.folder_page(folder, offset, limit).map_err(err)).await
}

/// Where a Song is in the Files tree: its folder and its position among the files there.
#[tauri::command]
async fn file_position(
    song: SongId,
    state: Shared<'_>,
) -> Result<Option<opentransorma_core::library::songs::FilePosition>, String> {
    let library = state.library.clone();
    blocking(move || library.file_position(song).map_err(err)).await
}

#[tauri::command]
async fn songs_by_id(ids: Vec<SongId>, state: Shared<'_>) -> Result<Vec<SongRow>, String> {
    let library = state.library.clone();
    blocking(move || library.songs_by_id(ids).map_err(err)).await
}

// ---- The Queue ---------------------------------------------------------------------

/// The Queue as the UI shows it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct QueueView {
    entries: Vec<QueueEntry>,
    current_index: Option<usize>,
    repeat: Repeat,
    shuffle: bool,
    can_undo: bool,
    status: QueueStatus,
    position_ms: u64,
    /// The current Song's details.
    current: Option<SongRow>,
}

fn queue_view(state: &AppState) -> Result<QueueView, String> {
    let (mut view, current) = {
        let guard = state.queue.lock().unwrap();
        let Some(controller) = guard.as_ref() else {
            return Ok(QueueView {
                entries: Vec::new(),
                current_index: None,
                repeat: Repeat::Off,
                shuffle: false,
                can_undo: false,
                status: QueueStatus::Stopped,
                position_ms: 0,
                current: None,
            });
        };
        let queue = controller.queue();
        let view = QueueView {
            entries: queue.entries().to_vec(),
            current_index: queue.current_index(),
            repeat: queue.repeat(),
            shuffle: queue.shuffle(),
            can_undo: queue.can_undo(),
            status: controller.status(),
            position_ms: controller.position_ms(),
            current: None,
        };
        (view, queue.current().map(|e| e.song))
    };
    if let Some(song) = current {
        view.current = state
            .library
            .songs_by_id(vec![song])
            .ok()
            .and_then(|mut r| r.pop());
    }
    Ok(view)
}

/// Runs `f` on the Queue off the UI thread, then returns the Queue.
async fn with_queue(
    state: Arc<AppState>,
    f: impl FnOnce(&LibraryHandle, &mut QueueController) -> Result<(), String> + Send + 'static,
) -> Result<QueueView, String> {
    blocking(move || {
        {
            let mut guard = state.queue.lock().unwrap();
            let controller = guard.as_mut().ok_or("no library is open")?;
            f(&state.library, controller)?;
        }
        queue_view(&state)
    })
    .await
}

#[tauri::command]
async fn queue_state(state: Shared<'_>) -> Result<QueueView, String> {
    let state = Arc::clone(&state);
    blocking(move || queue_view(&state)).await
}

/// Play from the Files view: replaces the Queue with every Song in `folder`, in the
/// order shown, starting at `index`.
#[tauri::command]
async fn queue_play_folder(
    folder: String,
    index: usize,
    state: Shared<'_>,
) -> Result<QueueView, String> {
    let library = state.library.clone();
    let path = folder.clone();
    let songs = blocking(move || library.folder_songs(folder).map_err(err)).await?;
    with_queue(Arc::clone(&state), move |_, q| {
        q.play(songs, index, QueueSource::Folder { path });
        Ok(())
    })
    .await
}

/// Play: replaces the Queue with `songs`, starting at `start`.
#[tauri::command]
async fn queue_play(
    songs: Vec<SongId>,
    start: usize,
    source: QueueSource,
    state: Shared<'_>,
) -> Result<QueueView, String> {
    with_queue(Arc::clone(&state), move |library, q| {
        let songs = library.queue_songs(songs).map_err(err)?;
        q.play(songs, start, source);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn queue_play_next(songs: Vec<SongId>, state: Shared<'_>) -> Result<QueueView, String> {
    with_queue(Arc::clone(&state), move |library, q| {
        q.play_next(library.queue_songs(songs).map_err(err)?);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn queue_add(songs: Vec<SongId>, state: Shared<'_>) -> Result<QueueView, String> {
    with_queue(Arc::clone(&state), move |library, q| {
        q.add_to_queue(library.queue_songs(songs).map_err(err)?);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn queue_next(state: Shared<'_>) -> Result<QueueView, String> {
    with_queue(Arc::clone(&state), |_, q| {
        q.next();
        Ok(())
    })
    .await
}

#[tauri::command]
async fn queue_previous(state: Shared<'_>) -> Result<QueueView, String> {
    with_queue(Arc::clone(&state), |_, q| {
        q.previous();
        Ok(())
    })
    .await
}

#[tauri::command]
async fn queue_pause(state: Shared<'_>) -> Result<QueueView, String> {
    with_queue(Arc::clone(&state), |_, q| {
        q.pause();
        Ok(())
    })
    .await
}

#[tauri::command]
async fn queue_resume(state: Shared<'_>) -> Result<QueueView, String> {
    with_queue(Arc::clone(&state), |_, q| {
        q.resume();
        Ok(())
    })
    .await
}

#[tauri::command]
async fn queue_set_shuffle(on: bool, state: Shared<'_>) -> Result<QueueView, String> {
    with_queue(Arc::clone(&state), move |_, q| {
        q.set_shuffle(on);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn queue_set_repeat(repeat: Repeat, state: Shared<'_>) -> Result<QueueView, String> {
    with_queue(Arc::clone(&state), move |_, q| {
        q.set_repeat(repeat);
        Ok(())
    })
    .await
}

/// Undo "Queue replaced".
#[tauri::command]
async fn queue_undo(state: Shared<'_>) -> Result<QueueView, String> {
    with_queue(Arc::clone(&state), |_, q| {
        q.undo_replace();
        Ok(())
    })
    .await
}

#[tauri::command]
async fn queue_jump_to(entry: EntryId, state: Shared<'_>) -> Result<QueueView, String> {
    with_queue(Arc::clone(&state), move |_, q| {
        q.jump_to(entry);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn queue_remove(entry: EntryId, state: Shared<'_>) -> Result<QueueView, String> {
    with_queue(Arc::clone(&state), move |_, q| {
        q.remove(entry);
        Ok(())
    })
    .await
}

#[tauri::command]
async fn queue_move(entry: EntryId, to: usize, state: Shared<'_>) -> Result<QueueView, String> {
    with_queue(Arc::clone(&state), move |_, q| {
        q.move_entry(entry, to);
        Ok(())
    })
    .await
}

// ---- The player --------------------------------------------------------------------

#[tauri::command]
fn seek(position_ms: u64, state: Shared<'_>) -> Result<PlayerStatus, String> {
    state
        .engine
        .seek(Duration::from_millis(position_ms))
        .map_err(err)?;
    Ok(state.engine.status())
}

#[tauri::command]
fn set_volume(volume: f32, state: Shared<'_>) -> PlayerStatus {
    state.engine.set_volume(volume);
    state.engine.status()
}

/// Remembers the volume on this device, so it is applied when the app starts.
#[tauri::command]
fn save_volume(volume: f32, state: Shared<'_>) -> Result<(), String> {
    let mut settings = AudioSettings::load(&state.data).map_err(err)?;
    settings.volume = volume.clamp(0.0, 1.0);
    settings.save(&state.data).map_err(err)
}

#[tauri::command]
fn output_devices(state: Shared<'_>) -> Result<Vec<OutputDevice>, String> {
    state.engine.output_devices().map_err(err)
}

#[tauri::command]
fn set_output_device(id: Option<String>, state: Shared<'_>) -> Result<PlayerStatus, String> {
    state.engine.set_output_device(id.as_deref()).map_err(err)?;
    Ok(state.engine.status())
}

#[tauri::command]
fn player_status(state: Shared<'_>) -> PlayerStatus {
    state.engine.status()
}

// ---- Wiring ------------------------------------------------------------------------

/// `<app-data>/OpenTransorma` (docs/spec/library-database.md, "Where it lives").
fn app_data(app: &AppHandle) -> tauri::Result<AppData> {
    let dir = app.path().data_dir()?.join("OpenTransorma");
    let data = AppData::at(dir);
    Ok(match computer_name() {
        Some(name) => data.with_device_name(name),
        None => data,
    })
}

/// The name other devices see in this device's lease.
fn computer_name() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("scutil")
            .args(["--get", "ComputerName"])
            .output()
            .ok()?;
        let name = String::from_utf8(out.stdout).ok()?.trim().to_owned();
        (out.status.success() && !name.is_empty()).then_some(name)
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let data = app_data(app)?;
    let engine: Arc<dyn Player> = Arc::new(AudioEngine::new());
    match AudioSettings::load(&data) {
        Ok(settings) => settings.apply(&*engine),
        Err(e) => log::warn!("couldn't read the audio settings: {e}"),
    }

    let (session_tx, session_rx) = mpsc::channel();
    let plays: SharedPlays = Arc::default();
    let library = session::start(data.clone(), session_tx, Arc::clone(&plays));
    let lookup: Arc<dyn SongLookup> = Arc::new(library.clone());
    let player: Arc<dyn Player> =
        Arc::new(LibraryPlayer::new(Arc::clone(&engine), Arc::clone(&lookup)));
    let (fetch_tx, fetch_rx) = mpsc::channel();
    let files = Arc::new(LibrarySongFiles::new(lookup, fetch_tx));
    let queue: SharedQueue = Arc::default();
    let state = Arc::new(AppState {
        library: library.clone(),
        data: data.clone(),
        engine: Arc::clone(&engine),
        queue: Arc::clone(&queue),
        quitting: AtomicBool::new(false),
        quit_done: AtomicBool::new(false),
    });
    app.manage(Arc::clone(&state));
    app_icon::apply_saved(app, &data);
    lookup::start(app, library.clone(), data.clone());
    import::manage(app);
    let lastfm = lastfm::start(app, data.clone())?;
    let waveforms = waveform::start(app, data.clone(), Arc::clone(&queue), files.clone())?;

    // Library events: tell the UI, and give each opened Library its own Queue.
    let handle = app.clone();
    let (q, f) = (Arc::clone(&queue), Arc::clone(&files));
    let library_data = data.clone();
    let plays_to_send = Arc::clone(&lastfm);
    let w = Arc::clone(&waveforms);
    std::thread::Builder::new()
        .name("library-events".into())
        .spawn(move || {
            for event in session_rx {
                match event {
                    SessionEvent::Status(status) => {
                        let _ = handle.emit("library-status", status);
                    }
                    SessionEvent::TagProgress(progress) => {
                        let _ = handle.emit("tag-progress", progress);
                    }
                    SessionEvent::SongsChanged => {
                        let _ = handle.emit("songs-changed", ());
                    }
                    SessionEvent::Opened(id) => {
                        let files: Arc<dyn SongFiles> = f.clone();
                        let mut controller = QueueController::new(
                            Arc::clone(&player),
                            files,
                            ShuffleRng::from_entropy(),
                            Some(QueueStore::for_library(&library_data, id)),
                        );
                        forward_queue_events(&handle, controller.subscribe(), &w);
                        replace_queue(&q, Some(controller));
                        w.look_again();
                        let _ =
                            handle.emit("queue-event", serde_json::json!({ "type": "changed" }));
                    }
                    SessionEvent::Closed => {
                        replace_queue(&q, None);
                        w.look_again();
                    }
                    SessionEvent::PlayToSend => plays_to_send.wake(),
                }
            }
        })?;

    // Player events: tell the UI, count listening time and move the Queue on.
    let handle = app.clone();
    let player_events = engine.subscribe();
    let q = Arc::clone(&queue);
    let (plays_tx, plays_rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("player-events".into())
        .spawn(move || {
            for event in player_events {
                let _ = handle.emit("player-event", &event);
                let _ = plays_tx.send(event.clone());
                if let Some(controller) = q.lock().unwrap().as_mut() {
                    controller.handle_player_event(&event);
                }
            }
        })?;
    count_plays(
        plays,
        plays_rx,
        Arc::clone(&engine),
        library.clone(),
        data,
        lastfm,
    )?;

    // Downloads of Cloud-only Songs finishing.
    let q = Arc::clone(&queue);
    std::thread::Builder::new()
        .name("fetch-results".into())
        .spawn(move || {
            for (song, result) in fetch_rx {
                song_files::fetch_drained(&files, song);
                if let Some(controller) = q.lock().unwrap().as_mut() {
                    controller.fetch_finished(song, result);
                }
                // The next Song may be here now, which is no change to the Queue.
                waveforms.look_again();
            }
        })?;

    sleep::watch(library.clone());
    media_controls::start(app);
    library.open_last()?;
    Ok(())
}

/// Feeds the player's events and, every [`PlayTracker::TICK_INTERVAL`], its status to
/// the [`PlayTracker`], and records each listening that counts as a Play. Also tells
/// Last.fm's side which Song is playing now, for the user's profile.
fn count_plays(
    plays: SharedPlays,
    events: mpsc::Receiver<PlayerEvent>,
    engine: Arc<dyn Player>,
    library: LibraryHandle,
    data: AppData,
    lastfm: Arc<lastfm::Lastfm>,
) -> std::io::Result<()> {
    let mut now_playing = NowPlaying::default();
    std::thread::Builder::new()
        .name("plays".into())
        .spawn(move || {
            loop {
                let first = match events.recv_timeout(PlayTracker::TICK_INTERVAL) {
                    Ok(event) => Some(event),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                };
                let mut heard = Vec::new();
                let playing;
                {
                    let mut tracker = plays.lock().unwrap();
                    // Events first, then the status, as the tracker expects.
                    for event in first.into_iter().chain(events.try_iter()) {
                        heard.extend(tracker.on_event(&event, Moment::now()));
                        now_playing.on_event(&event);
                    }
                    let status = engine.status();
                    heard.extend(tracker.tick(&status, Moment::now()));
                    playing = now_playing.tick(&status, Moment::now());
                }
                if let Some(path) = playing {
                    lastfm.now_playing(&library, path);
                }
                for play in heard {
                    // Decided now: the Library may take a while to record it.
                    let to = opentransorma_core::lastfm::destination(&data, &play);
                    if library.send(move |s| s.record_play(&play, to)).is_err() {
                        return;
                    }
                }
            }
        })
        .map(|_| ())
}

fn forward_queue_events(
    handle: &AppHandle,
    events: mpsc::Receiver<QueueEvent>,
    waveforms: &Arc<waveform::Waveforms>,
) {
    let (handle, waveforms) = (handle.clone(), Arc::clone(waveforms));
    let spawned = std::thread::Builder::new()
        .name("queue-events".into())
        .spawn(move || {
            for event in events {
                match &event {
                    QueueEvent::Changed => waveforms.look_again(),
                    QueueEvent::NowPlaying { song, .. } => waveforms.playing(*song),
                    _ => {}
                }
                let _ = handle.emit("queue-event", event);
            }
        });
    if let Err(e) = spawned {
        log::warn!("couldn't forward Queue events: {e}");
    }
}

/// Swaps the Queue, saving and stopping the old one.
fn replace_queue(queue: &SharedQueue, new: Option<QueueController>) {
    let old = std::mem::replace(&mut *queue.lock().unwrap(), new);
    if let Some(mut old) = old {
        old.pause();
        if let Err(e) = old.save() {
            log::warn!("couldn't save the Queue: {e}");
        }
    }
}

/// Saves the Queue, then closes the Library: publishes it and releases the lease.
/// Runs once.
fn shut_down(state: &AppState) {
    if state.quitting.swap(true, Ordering::SeqCst) {
        return;
    }
    replace_queue(&state.queue, None);
    state.engine.stop();
    state.library.shutdown();
    state.quit_done.store(true, Ordering::SeqCst);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    diagnostics::install_panic_hook();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            app.handle()
                .plugin(diagnostics::log_plugin(diagnostics::log_config(cfg!(
                    debug_assertions
                ))))?;
            log::info!(
                "OpenTransorma {} starting on {} {}",
                app.package_info().version,
                std::env::consts::OS,
                std::env::consts::ARCH
            );
            updates::register(app.handle())?;
            setup(app.handle())
        })
        .invoke_handler(tauri::generate_handler![
            core_version,
            library_status,
            open_library_folder,
            answer_lease,
            answer_divergence,
            rescan,
            folder_listing,
            folder_page,
            file_position,
            songs_by_id,
            queue_state,
            queue_play_folder,
            queue_play,
            queue_play_next,
            queue_add,
            queue_next,
            queue_previous,
            queue_pause,
            queue_resume,
            queue_set_shuffle,
            queue_set_repeat,
            queue_undo,
            queue_jump_to,
            queue_remove,
            queue_move,
            now_playing::song_details,
            browse::browse_home,
            browse::browse_count,
            browse::browse_page,
            browse::artist_view,
            browse::album_view,
            browse::tagged_view,
            browse::tagged_songs,
            browse::song_view,
            browse::browse_play,
            browse::browse_add_to_queue,
            browse::browse_play_next,
            browse::browse_resolve,
            browse::browse_song_ids,
            browse::browse_info,
            now_playing::song_artwork,
            search::search_library,
            seek,
            set_volume,
            save_volume,
            output_devices,
            set_output_device,
            player_status,
            playlists::playlist_tree,
            playlists::playlist_view,
            playlists::playlist_create,
            playlists::playlist_create_folder,
            playlists::playlist_rename,
            playlists::playlist_rename_folder,
            playlists::playlist_move,
            playlists::playlist_move_folder,
            playlists::playlist_add,
            playlists::playlist_remove_entries,
            playlists::playlist_move_entries,
            playlists::playlist_apply_order,
            playlists::playlist_restore_order,
            playlists::playlist_delete,
            playlists::playlist_delete_folder,
            playlists::playlist_undo_delete,
            playlists::playlist_play,
            playlists::playlist_play_folder,
            playlists::playlist_from_queue,
            playlists::playlist_export,
            playlists::playlist_export_folder,
            playlists::playlist_export_folder_combined,
            playlist_covers::playlist_covers,
            housekeeping::crate_overview,
            housekeeping::crate_items,
            housekeeping::crate_dismiss,
            housekeeping::crate_undismiss,
            housekeeping::crate_mark_reviewed,
            housekeeping::crate_relink,
            housekeeping::crate_swap_in,
            housekeeping::crate_remove,
            housekeeping::crate_pick_match,
            housekeeping::crate_accept_link,
            housekeeping::crate_reject_link,
            housekeeping::recording_unlink,
            housekeeping::recording_undo,
            housekeeping::version_link,
            housekeeping::version_unlink,
            housekeeping::version_undo,
            housekeeping::crate_reimport_playlist,
            housekeeping::crate_keep_my_playlist,
            housekeeping::crate_split_on,
            housekeeping::crate_never_split,
            housekeeping::crate_variant_songs,
            housekeeping::crate_gap_checklist,
            housekeeping::crate_set_gap_checklist,
            housekeeping::crate_find_entry,
            housekeeping::crate_remove_entry,
            housekeeping::crate_add_by_hand,
            housekeeping::crate_set_note,
            housekeeping::crate_done,
            download::crate_download_size,
            download::crate_download_and_read,
            download::crate_cancel_download,
            download::crate_download_progress,
            tag_editor::tags_editor_view,
            tag_editor::tags_completions,
            tag_editor::tags_save,
            tag_editor::tags_last_edit,
            tag_editor::tags_undo,
            tag_editor::tags_never_split,
            tag_editor::tags_set_song_separators,
            tag_editor::crate_retry_write,
            tag_editor::crate_pick_spelling,
            lookup::lookup_settings,
            lookup::lookup_set_enabled,
            lookup::lookup_set_discogs_token,
            lookup::lookup_status,
            lookup::lookup_songs,
            lookup::lookup_suggestions,
            lookup::lookup_accept,
            lookup::lookup_dismiss,
            lookup::lookup_suggestion_cover,
            lastfm::lastfm_status,
            lastfm::lastfm_open_key_page,
            lastfm::lastfm_connect,
            lastfm::lastfm_cancel,
            lastfm::lastfm_confirm_account,
            lastfm::lastfm_set_send_plays,
            lastfm::lastfm_set_show_now_playing,
            lastfm::lastfm_disconnect,
            lastfm::lastfm_remove_key,
            import::import_view,
            import::import_count,
            import::import_add,
            import::import_add_contents,
            import::import_dropped_paths,
            import::import_remove,
            import::import_set_duplicate,
            import::import_set_destination,
            import::import_set_pattern,
            import::import_set_convert_to,
            import::import_set_conversion,
            import::import_cancel,
            import::import_editor_view,
            import::import_save,
            import::import_look_up,
            import::import_accept,
            import::import_dismiss,
            import::import_suggestion_cover,
            import::import_run,
            import::import_trash_originals,
            waveform::waveform,
            waveform::waveform_settings,
            waveform::waveform_save_settings,
            app_icon::app_icon_settings,
            app_icon::set_app_icon,
            app_icon::app_icon_preview,
            diagnostics::log_folder,
            diagnostics::reveal_log_folder,
            reveal::reveal_song
        ])
        .build(tauri::generate_context!())
        .expect("error while building OpenTransorma");

    // Quitting publishes the Library, which can take a moment: keep the process alive
    // (off the UI thread) until it is done, then exit. Tauri doesn't report system
    // sleep: [`sleep::watch`] publishes before it.
    app.run(|handle, event| match event {
        RunEvent::ExitRequested { api, .. } => {
            let state = handle.state::<Arc<AppState>>().inner().clone();
            if state.quit_done.load(Ordering::SeqCst) {
                return;
            }
            api.prevent_exit();
            if !state.quitting.load(Ordering::SeqCst) {
                let handle = handle.clone();
                std::thread::spawn(move || {
                    shut_down(&state);
                    handle.exit(0);
                });
            }
        }
        RunEvent::Exit => {
            // Reached without ExitRequested (e.g. some platform quit paths).
            if let Some(state) = handle.try_state::<Arc<AppState>>() {
                shut_down(&state);
            }
        }
        _ => {}
    });
}
