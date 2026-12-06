//! Import (docs/spec/import.md): thin commands over `opentransorma_core::import`.
//!
//! The open Library's staging area is kept here, loaded when first needed. Commands
//! that run on the Library thread take the staging lock inside it; nothing holds the
//! staging lock while waiting for the Library thread, so the two never wait on each
//! other. Reading dropped files, writing staged copies, copying into the Root Folder and
//! looking up online all happen on blocking workers, never on the UI or Library thread.
//!
//! Events: `import-changed` when the staged files change, `import-progress` while an
//! Import runs (with the file being converted and how far, #135), and `songs-changed`
//! and `crate-changed` after it. **Cancel** (`import_cancel`) stops an Import between
//! files, and a conversion partway; what is done stays done.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use opentransorma_core::convert;
use opentransorma_core::import::{
    self, AddReport, Conversion, Duplicate, ImportError, ImportReport, ImportResult, ImportView,
    Staging,
};
use opentransorma_core::library::Library;
use opentransorma_core::lookup::{self, Field, LookupSettings};
use opentransorma_core::queue::SongId;
use opentransorma_core::tag_editor::{EditRequest, EditorView, SaveSummary};
use opentransorma_core::tags::write::CoverEdit;
use serde::Serialize;
use tauri::ipc::{InvokeBody, Request};
use tauri::{AppHandle, Emitter, Manager, State};
use uuid::Uuid;

use crate::lookup::LookupWorker;
use crate::session::LibraryHandle;
use crate::tag_editor::CoverInput;
use crate::{Shared, blocking, err};

/// The staging area of the open Library, the originals of the last Import, and whether
/// the running Import was cancelled.
#[derive(Default)]
pub struct ImportState {
    staging: Arc<Mutex<Option<Staging>>>,
    originals: Mutex<Vec<PathBuf>>,
    cancel: Arc<AtomicBool>,
}

type Imports<'a> = State<'a, ImportState>;

/// Lets the commands reach the staging area. Call once, at setup.
pub fn manage(app: &AppHandle) {
    app.manage(ImportState::default());
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Runs `f` on the open Library.
fn on_library<R: Send + 'static>(
    library: &LibraryHandle,
    f: impl FnOnce(&Library) -> Result<R, ImportError> + Send + 'static,
) -> Result<R, String> {
    library
        .with_library(move |l| Ok(f(l)))
        .map_err(err)?
        .map_err(err)
}

/// The staging area of `library` (loaded the first time, or when another Library was
/// opened since).
fn staging_of<'a>(
    slot: &'a Mutex<Option<Staging>>,
    app_data: &opentransorma_core::app_data::AppData,
    library: opentransorma_core::library::LibraryId,
) -> Result<MutexGuard<'a, Option<Staging>>, ImportError> {
    let mut guard = lock(slot);
    if guard.as_ref().is_none_or(|s| s.library() != library) {
        *guard = Some(Staging::open(app_data, library)?);
    }
    Ok(guard)
}

/// The open Library's id and Root Folder.
fn open_library(
    library: &LibraryHandle,
) -> Result<(opentransorma_core::library::LibraryId, PathBuf), String> {
    on_library(library, |l| Ok((l.id(), l.root_folder().to_owned())))
}

/// Runs `f` with the open Library's staging area (not on the Library thread).
fn with_staging<R>(
    state: &crate::AppState,
    slot: &Mutex<Option<Staging>>,
    f: impl FnOnce(&mut Staging) -> Result<R, ImportError>,
) -> Result<R, String> {
    let (id, _) = open_library(&state.library)?;
    let mut guard = staging_of(slot, &state.data, id).map_err(err)?;
    let staging = guard.as_mut().ok_or("no Library is open")?;
    f(staging).map_err(err)
}

/// Runs `f` on the Library thread with the open Library and its staging area.
fn on_library_with_staging<R: Send + 'static>(
    state: &crate::AppState,
    slot: &Arc<Mutex<Option<Staging>>>,
    f: impl FnOnce(&Library, &mut Staging) -> Result<R, ImportError> + Send + 'static,
) -> Result<R, String> {
    let slot = Arc::clone(slot);
    let data = state.data.clone();
    on_library(&state.library, move |l| {
        let mut guard = staging_of(&slot, &data, l.id())?;
        let staging = guard.as_mut().ok_or(ImportError::NotStaged)?;
        f(l, staging)
    })
}

fn changed(app: &AppHandle) {
    let _ = app.emit("import-changed", ());
}

/// The Import page: every staged file, with its gaps and duplicates.
#[tauri::command]
pub async fn import_view(state: Shared<'_>, imports: Imports<'_>) -> Result<ImportView, String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    blocking(move || on_library_with_staging(&state, &slot, |l, s| s.view(l))).await
}

/// How many files are staged (for the Files tab), without reading the Library.
#[tauri::command]
pub async fn import_count(state: Shared<'_>, imports: Imports<'_>) -> Result<usize, String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    blocking(move || with_staging(&state, &slot, |s| Ok(s.files().len()))).await
}

/// Stages the audio files in `paths` (files, and folders searched to any depth). Only
/// reads them.
#[tauri::command]
pub async fn import_add(
    paths: Vec<PathBuf>,
    app: AppHandle,
    state: Shared<'_>,
    imports: Imports<'_>,
) -> Result<AddReport, String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    let report = blocking(move || {
        let (id, root) = open_library(&state.library)?;
        let staged = staging_of(&slot, &state.data, id)
            .map_err(err)?
            .as_ref()
            .map(Staging::originals)
            .unwrap_or_default();
        // Read without holding the staging: it takes a while.
        let read = import::read_paths(&paths, &root, &staged);
        let mut guard = staging_of(&slot, &state.data, id).map_err(err)?;
        let staging = guard.as_mut().ok_or("no Library is open")?;
        staging.add_read(read).map_err(err)
    })
    .await?;
    changed(&app);
    Ok(report)
}

/// Stages a dropped file of which only the contents came (the system gave no path):
/// the request's body is the file, its `x-file-name` header the name (URI-encoded).
#[tauri::command]
pub async fn import_add_contents(
    request: Request<'_>,
    app: AppHandle,
    state: Shared<'_>,
    imports: Imports<'_>,
) -> Result<AddReport, String> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("the file's contents didn't arrive".into());
    };
    let bytes = bytes.clone();
    let name = request
        .headers()
        .get("x-file-name")
        .and_then(|v| v.to_str().ok())
        .map(decode_uri_component)
        .unwrap_or_default();
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    let report = blocking(move || {
        let (id, _) = open_library(&state.library)?;
        let mut guard = staging_of(&slot, &state.data, id).map_err(err)?;
        let staging = guard.as_mut().ok_or("no Library is open")?;
        staging.add_contents(&name, &bytes).map_err(err)
    })
    .await?;
    changed(&app);
    Ok(report)
}

/// `encodeURIComponent` undone.
fn decode_uri_component(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = text
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The paths of the files just dropped on the window, when the system tells: on macOS
/// the drag pasteboard holds them. `names` are the dropped items' names as the page saw
/// them; the paths are only given if they are exactly those, so a stale pasteboard is
/// never used. `None` elsewhere, or if they don't match.
#[tauri::command]
pub fn import_dropped_paths(names: Vec<String>) -> Option<Vec<PathBuf>> {
    matching_paths(dropped_paths(), &names)
}

fn matching_paths(paths: Vec<PathBuf>, names: &[String]) -> Option<Vec<PathBuf>> {
    let mut found: Vec<String> = paths
        .iter()
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    let mut wanted = names.to_vec();
    found.sort();
    wanted.sort();
    (!paths.is_empty() && found == wanted).then_some(paths)
}

#[cfg(target_os = "macos")]
fn dropped_paths() -> Vec<PathBuf> {
    use objc2::ClassType;
    use objc2_app_kit::{NSPasteboard, NSPasteboardNameDrag};
    use objc2_foundation::{NSArray, NSURL};
    // SAFETY: a constant AppKit exports; reading the drag pasteboard is allowed off the
    // main thread.
    let pasteboard = NSPasteboard::pasteboardWithName(unsafe { NSPasteboardNameDrag });
    let classes = NSArray::from_slice(&[NSURL::class()]);
    // SAFETY: asking for NSURL objects, which is what the array holds.
    let Some(items) = (unsafe { pasteboard.readObjectsForClasses_options(&classes, None) }) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let url = item.downcast_ref::<NSURL>()?;
            if !url.isFileURL() {
                return None;
            }
            Some(PathBuf::from(url.filePathURL()?.path()?.to_string()))
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn dropped_paths() -> Vec<PathBuf> {
    Vec::new()
}

/// Takes files out of staging; their originals are untouched.
#[tauri::command]
pub async fn import_remove(
    files: Vec<Uuid>,
    app: AppHandle,
    state: Shared<'_>,
    imports: Imports<'_>,
) -> Result<usize, String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    let n = blocking(move || with_staging(&state, &slot, |s| s.remove(&files))).await?;
    changed(&app);
    Ok(n)
}

/// What to do with these files if their audio is already in the Library.
#[tauri::command]
pub async fn import_set_duplicate(
    files: Vec<Uuid>,
    duplicate: Duplicate,
    app: AppHandle,
    state: Shared<'_>,
    imports: Imports<'_>,
) -> Result<(), String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    blocking(move || with_staging(&state, &slot, |s| s.set_duplicate(&files, duplicate))).await?;
    changed(&app);
    Ok(())
}

/// Where one staged file goes (root-relative, file name included), or with `None` where
/// the pattern puts it.
#[tauri::command]
pub async fn import_set_destination(
    file: Uuid,
    destination: Option<String>,
    app: AppHandle,
    state: Shared<'_>,
    imports: Imports<'_>,
) -> Result<(), String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    blocking(move || with_staging(&state, &slot, |s| s.set_destination(file, destination))).await?;
    changed(&app);
    Ok(())
}

/// Sets the open Library's own pattern for organizing imported files (and the folder
/// compilations go in), or with no `template` goes back to the learned one.
#[tauri::command]
pub async fn import_set_pattern(
    template: Option<String>,
    compilations: Option<String>,
    app: AppHandle,
    state: Shared<'_>,
    imports: Imports<'_>,
) -> Result<(), String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    blocking(move || {
        on_library_with_staging(&state, &slot, move |l, s| {
            s.set_pattern(l, template.as_deref(), compilations.as_deref())
        })
    })
    .await?;
    changed(&app);
    Ok(())
}

/// How these files are stored on Import: `keep`, a format to convert them to (`flac`,
/// `aac`, `alac`), or with `null` the page's default.
#[tauri::command]
pub async fn import_set_convert_to(
    files: Vec<Uuid>,
    choice: Option<String>,
    app: AppHandle,
    state: Shared<'_>,
    imports: Imports<'_>,
) -> Result<(), String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    blocking(move || with_staging(&state, &slot, |s| s.set_convert_to(&files, choice))).await?;
    changed(&app);
    Ok(())
}

/// The page's conversion settings: how uncompressed files are stored by default, and
/// AAC's bit rate.
#[tauri::command]
pub async fn import_set_conversion(
    conversion: Conversion,
    app: AppHandle,
    state: Shared<'_>,
    imports: Imports<'_>,
) -> Result<(), String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    blocking(move || with_staging(&state, &slot, |s| s.set_conversion(conversion))).await?;
    changed(&app);
    Ok(())
}

/// What the tag editor shows for staged files.
#[tauri::command]
pub async fn import_editor_view(
    files: Vec<Uuid>,
    state: Shared<'_>,
    imports: Imports<'_>,
) -> Result<EditorView, String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    blocking(move || on_library_with_staging(&state, &slot, move |l, s| s.editor_view(l, &files)))
        .await
}

/// Writes an edit to staged files: each gets its own copy (the original is never
/// written), written through the tag editor's write guard.
fn save_staged(
    state: &crate::AppState,
    slot: &Arc<Mutex<Option<Staging>>>,
    app: &AppHandle,
    request: EditRequest,
    cover: Option<CoverEdit>,
) -> Result<SaveSummary, String> {
    let (id, _) = open_library(&state.library)?;
    let files: Vec<Uuid> = request.songs.iter().map(|s| s.0).collect();
    let targets = {
        let mut guard = staging_of(slot, &state.data, id).map_err(err)?;
        let staging = guard.as_mut().ok_or("no Library is open")?;
        staging.prepare_edit(&files).map_err(err)?
    };
    let mut request = request;
    request.cover = cover;
    let plan = on_library(&state.library, move |l| {
        import::plan_staged_edit(l, request, &targets)
    })?;
    let total = plan.jobs.len();
    let mut summary = SaveSummary::default();
    for (i, job) in plan.jobs.iter().enumerate() {
        let outcome = job.write(plan.allow_downloads);
        let report = {
            let mut guard = staging_of(slot, &state.data, id).map_err(err)?;
            let staging = guard.as_mut().ok_or("no Library is open")?;
            staging.record_edit(job, outcome).map_err(err)?
        };
        summary.add(report);
        let _ = app.emit(
            "tag-save-progress",
            serde_json::json!({ "done": i + 1, "total": total }),
        );
    }
    changed(app);
    Ok(summary)
}

/// Saves the tag editor's changes to staged files.
#[tauri::command]
pub async fn import_save(
    request: EditRequest,
    cover: Option<CoverInput>,
    app: AppHandle,
    state: Shared<'_>,
    imports: Imports<'_>,
) -> Result<SaveSummary, String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    blocking(move || {
        let cover = cover.map(CoverInput::into_edit).transpose()?;
        save_staged(&state, &slot, &app, request, cover)
    })
    .await
}

/// What **Look up online…** found for staged files.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LookedUp {
    /// Suggestions now on offer for these files.
    pub suggestions: usize,
    /// Files looked up whose Tags were too few to ask with (no Artist, or no Album and
    /// no Title).
    pub too_little: usize,
}

/// **Look up online…** for staged files: asks MusicBrainz (and Discogs with the user's
/// token) now, one Album at a time, and keeps what it finds with each file. Refused
/// while online lookup is off in Settings.
#[tauri::command]
pub async fn import_look_up(
    files: Vec<Uuid>,
    app: AppHandle,
    state: Shared<'_>,
    imports: Imports<'_>,
    worker: State<'_, Arc<LookupWorker>>,
) -> Result<LookedUp, String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    let lookup = worker.lookup();
    let looked_up = blocking(move || {
        let settings = LookupSettings::load(&state.data).map_err(err)?;
        if !settings.enabled {
            return Err("Online lookup is off. Turn it on in Settings to look files up.".into());
        }
        let lookup = lookup.ok_or("Online lookup isn't available on this device.")?;
        let groups = with_staging(&state, &slot, |s| Ok(s.lookup_groups(&files)))?;
        let mut found = Vec::new();
        for mut group in groups {
            group.check_covers();
            found.extend(
                lookup
                    .look_up(&group, settings.discogs_token())
                    .map_err(|e| format!("Couldn't look up online: {e}"))?,
            );
        }
        let too_little = found
            .iter()
            .filter(|o| o.outcome == lookup::Outcome::TooLittle)
            .count();
        let suggestions = with_staging(&state, &slot, |s| s.record_lookup(&found))?;
        Ok(LookedUp {
            suggestions,
            too_little,
        })
    })
    .await?;
    changed(&app);
    Ok(looked_up)
}

/// Accepts suggestions for one staged file: writes them to its copy, as the tag editor
/// would.
#[tauri::command]
pub async fn import_accept(
    file: Uuid,
    fields: Vec<Field>,
    app: AppHandle,
    state: Shared<'_>,
    imports: Imports<'_>,
    worker: State<'_, Arc<LookupWorker>>,
) -> Result<SaveSummary, String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    let lookup = worker.lookup();
    blocking(move || {
        let (request, cover) = with_staging(&state, &slot, |s| s.accept(file, &fields))?;
        let cover = cover
            .and_then(|sha| lookup.as_ref()?.cache().cover(&sha))
            .map(CoverEdit::Replace);
        if request.changes.is_empty() && cover.is_none() {
            changed(&app);
            return Ok(SaveSummary::default());
        }
        save_staged(&state, &slot, &app, request, cover)
    })
    .await
}

/// Drops suggestions for one staged file.
#[tauri::command]
pub async fn import_dismiss(
    file: Uuid,
    fields: Vec<Field>,
    app: AppHandle,
    state: Shared<'_>,
    imports: Imports<'_>,
) -> Result<(), String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    blocking(move || with_staging(&state, &slot, |s| s.dismiss(file, &fields))).await?;
    changed(&app);
    Ok(())
}

/// A suggested cover's image bytes, for a staged file; empty when this device doesn't
/// have it.
#[tauri::command]
pub async fn import_suggestion_cover(
    sha: String,
    worker: State<'_, Arc<LookupWorker>>,
) -> Result<tauri::ipc::Response, String> {
    let lookup = worker.lookup();
    blocking(move || {
        let bytes = lookup
            .and_then(|l| l.cache().cover(&sha))
            .unwrap_or_default();
        Ok(tauri::ipc::Response::new(bytes))
    })
    .await
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportProgress {
    done: usize,
    total: usize,
    /// The file being converted, and how far (0 to 1).
    converting: Option<String>,
    fraction: Option<f64>,
}

impl ImportProgress {
    fn files(done: usize, total: usize) -> Self {
        Self {
            done,
            total,
            converting: None,
            fraction: None,
        }
    }
}

/// **Cancel** on the Import page: the running Import stops after the file being copied,
/// or partway through the one being converted (which then stays staged).
#[tauri::command]
pub fn import_cancel(imports: Imports<'_>) {
    imports.cancel.store(true, Ordering::Relaxed);
}

/// **Import**: copies every staged file that can go where the Library's pattern puts it
/// (`organize`), or else into `folder` (inside the Root Folder; `None` for the Root
/// Folder), file by file, and records the copies as Songs. A file's own destination
/// wins either way. Refused while the Library is open read-only.
#[tauri::command]
pub async fn import_run(
    folder: Option<PathBuf>,
    organize: Option<bool>,
    app: AppHandle,
    state: Shared<'_>,
    imports: Imports<'_>,
) -> Result<ImportReport, String> {
    let state = Arc::clone(&state);
    let slot = Arc::clone(&imports.staging);
    let progress = app.clone();
    let cancel = Arc::clone(&imports.cancel);
    cancel.store(false, Ordering::Relaxed);
    let result = blocking(move || {
        let app = progress;
        let device = state.data.device().map_err(err)?.device_id;
        let plan = on_library_with_staging(&state, &slot, move |l, s| {
            if organize.unwrap_or(false) {
                import::plan_organized_import(l, s)
            } else {
                import::plan_import(l, s, folder.as_deref())
            }
        })?;
        let mut report = ImportReport {
            skipped: plan.skipped,
            ..ImportReport::default()
        };
        let total = plan.jobs.len();
        for (i, job) in plan.jobs.into_iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                report.cancelled(&job);
                continue;
            }
            let converting = job.converts_to().map(|_| job.name.clone());
            let emit = |fraction: f64| {
                let _ = app.emit(
                    "import-progress",
                    ImportProgress {
                        converting: converting.clone(),
                        fraction: Some(fraction),
                        ..ImportProgress::files(i, total)
                    },
                );
            };
            if converting.is_some() {
                emit(0.0);
            }
            let control = convert::Control {
                cancel: Some(&cancel),
                progress: Some(&emit),
            };
            let copied = job.copy_with(&move_to_trash, control);
            let slot = Arc::clone(&slot);
            let data = state.data.clone();
            let result = on_library(&state.library, move |l| {
                let result = import::record_import(l, device, &job, copied)?;
                if let ImportResult::Imported(imported) = &result
                    && let Some(staging) = staging_of(&slot, &data, l.id())?.as_mut()
                {
                    staging.remove(&[imported.file])?;
                }
                Ok(result)
            });
            match result {
                Ok(result) => report.add(result),
                Err(e) => {
                    // The Library went away or refused: stop, keeping what is done.
                    log::warn!("import stopped: {e}");
                    let _ = app.emit("import-progress", ImportProgress::files(i, total));
                    return Ok((report, Some(e)));
                }
            }
            let _ = app.emit("import-progress", ImportProgress::files(i + 1, total));
        }
        Ok((report, None))
    })
    .await;
    changed(&app);
    let (report, stopped) = result?;
    if !report.imported.is_empty() {
        let songs: Vec<SongId> = report.imported.iter().map(|i| i.song).collect();
        let _ = app.emit(
            "songs-changed",
            serde_json::json!({ "songs": songs, "covers": songs }),
        );
        let _ = app.emit("crate-changed", ());
    }
    *lock(&imports.originals) = report
        .imported
        .iter()
        .filter_map(|i| i.original.clone())
        .collect();
    match stopped {
        Some(e) if report.imported.is_empty() => Err(e),
        _ => Ok(report),
    }
}

/// What **Move the originals to the Trash** did.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trashed {
    pub moved: usize,
    pub failed: Vec<TrashFailure>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashFailure {
    pub path: PathBuf,
    pub reason: String,
}

/// **Move the originals to the Trash**, after an Import: the originals of the files the
/// last Import copied (and only those), each moved to the system's Trash.
#[tauri::command]
pub async fn import_trash_originals(imports: Imports<'_>) -> Result<Trashed, String> {
    let originals = std::mem::take(&mut *lock(&imports.originals));
    blocking(move || {
        let mut out = Trashed::default();
        for path in originals {
            if std::fs::symlink_metadata(&path).is_err() {
                continue;
            }
            match move_to_trash(&path) {
                Ok(()) => out.moved += 1,
                Err(e) => out.failed.push(TrashFailure {
                    path,
                    reason: e.to_string(),
                }),
            }
        }
        Ok(out)
    })
    .await
}

/// Moves a file to the system's Trash (Recycle Bin on Windows). On macOS through the
/// file manager, which asks for no permission (Finder's way would ask to control
/// Finder).
fn move_to_trash(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let context = {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        let mut context = trash::TrashContext::default();
        context.set_delete_method(DeleteMethod::NsFileManager);
        context
    };
    #[cfg(not(target_os = "macos"))]
    let context = trash::TrashContext::default();
    context
        .delete(path)
        .map_err(|e| std::io::Error::other(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_paths_are_used_only_when_they_are_the_dropped_files() {
        let paths = vec![PathBuf::from("/a/One.mp3"), PathBuf::from("/b/Two")];
        let names = |n: &[&str]| n.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            matching_paths(paths.clone(), &names(&["Two", "One.mp3"])),
            Some(paths.clone())
        );
        assert_eq!(matching_paths(paths.clone(), &names(&["One.mp3"])), None);
        assert_eq!(matching_paths(paths, &names(&["Other.mp3", "Two"])), None);
        assert_eq!(matching_paths(Vec::new(), &[]), None);
    }

    #[test]
    fn file_names_come_through_uri_encoding() {
        assert_eq!(decode_uri_component("Caf%C3%A9%20%231.mp3"), "Café #1.mp3");
        assert_eq!(decode_uri_component("100%"), "100%");
    }
}
