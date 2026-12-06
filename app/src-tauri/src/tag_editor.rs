//! The tag editor (docs/spec/tag-editing.md): thin commands over
//! `opentransorma_core::tag_editor`.
//!
//! A save is planned on the Library thread, then each file is written on a blocking
//! worker (never the UI thread, never the Library thread, so the Library stays usable
//! during a bulk save) and recorded on the Library thread as soon as it is written.
//! `tag-save-progress` reports each file; `songs-changed` and `crate-changed` follow a
//! save that changed anything. The last edit is kept, in memory, for **Undo**.
//! Changes to a read-only Library fail with the core's "open read-only" error.

use std::path::PathBuf;
use std::sync::Mutex;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use opentransorma_core::facets;
use opentransorma_core::library::Library;
use opentransorma_core::queue::SongId;
use opentransorma_core::tag_editor::completions::{self, Completion};
use opentransorma_core::tag_editor::{
    self, EditRequest, EditorError, EditorView, SavePlan, SaveSummary, SongResult, UndoEdit,
};
use opentransorma_core::tags::write::{self, CoverEdit};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::search::Latest;
use crate::session::LibraryHandle;
use crate::{Shared, blocking, err};

/// The last edit, for Undo. One level, for this session.
static LAST_EDIT: Mutex<Option<UndoEdit>> = Mutex::new(None);

/// Runs `f` on the open Library.
fn on_library<R: Send + 'static>(
    library: &LibraryHandle,
    f: impl FnOnce(&Library) -> Result<R, EditorError> + Send + 'static,
) -> Result<R, String> {
    library
        .with_library(move |l| Ok(f(l)))
        .map_err(err)?
        .map_err(err)
}

/// A new front cover: an image file the user picked, an image pasted into the editor
/// (its bytes, base64), or none.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum CoverInput {
    Replace { path: PathBuf },
    Pasted { data: String },
    Remove,
}

impl CoverInput {
    /// The cover edit to save, checked once (format and size) before any file is
    /// written, whichever way the image came.
    pub(crate) fn into_edit(self) -> Result<CoverEdit, String> {
        let bytes = match self {
            CoverInput::Remove => return Ok(CoverEdit::Remove),
            CoverInput::Replace { path } => {
                std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?
            }
            CoverInput::Pasted { data } => BASE64
                .decode(data.as_bytes())
                .map_err(|e| format!("the pasted image couldn't be read: {e}"))?,
        };
        write::check_cover(&bytes).map_err(err)?;
        Ok(CoverEdit::Replace(bytes))
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SaveProgress {
    done: usize,
    total: usize,
}

/// The `songs-changed` payload after a save: the Songs written, and those whose front
/// cover changed, so every view showing them reads them again at once and drops their
/// cached artwork. (Other `songs-changed` events carry nothing: anything may have
/// changed.)
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct SongsChanged {
    songs: Vec<SongId>,
    covers: Vec<SongId>,
}

/// Writes every file of `plan` in turn, recording each on the Library thread. What it
/// saved becomes the edit Undo puts back, or with `continues` joins it.
fn run(
    library: &LibraryHandle,
    app: &AppHandle,
    plan: SavePlan,
    continues: bool,
) -> Result<SaveSummary, String> {
    let total = plan.jobs.len();
    let mut summary = SaveSummary::default();
    let mut undo = None::<UndoEdit>;
    let mut changed = SongsChanged::default();
    let result = (|| {
        for (i, job) in plan.jobs.into_iter().enumerate() {
            let (song, cover) = (job.song, job.edits_cover());
            let outcome = job.write(plan.allow_downloads);
            if matches!(outcome.result, SongResult::Saved) {
                changed.songs.push(song);
                if cover {
                    changed.covers.push(song);
                }
            }
            let recorded = on_library(library, move |l| {
                let id = l.id();
                tag_editor::record(l, &job, outcome).map(|r| (id, r))
            })?;
            let (id, recorded) = recorded;
            if let Some(entry) = recorded.undo {
                undo.get_or_insert_with(|| UndoEdit::new(id))
                    .songs
                    .push(entry);
            }
            summary.add(recorded.report);
            let _ = app.emit("tag-save-progress", SaveProgress { done: i + 1, total });
        }
        Ok::<_, String>(())
    })();
    if summary.saved > 0 || !summary.failed.is_empty() {
        let _ = app.emit("songs-changed", &changed);
        let _ = app.emit("crate-changed", ());
    }
    let mut last = LAST_EDIT.lock().unwrap_or_else(|e| e.into_inner());
    match (last.as_mut(), undo) {
        (Some(earlier), Some(undo)) if continues && earlier.library == undo.library => {
            earlier.songs.extend(undo.songs);
        }
        (_, undo) if !continues || undo.is_some() => *last = undo,
        _ => {}
    }
    result.map(|()| summary)
}

/// Which `latestOnly` completions request is the newest.
static COMPLETIONS: Latest = Latest::new();

/// Values the Library has for `field` matching `typed`, for the editor's suggestions
/// (`tag_editor::completions`). Asked with nothing typed, it only gets the field's
/// values ready. Like `search_library`, a `latest_only` request that a newer one
/// overtook while it waited for the Library thread is skipped and answers `None`.
#[tauri::command]
pub async fn tags_completions(
    field: String,
    typed: String,
    limit: usize,
    latest_only: bool,
    state: Shared<'_>,
) -> Result<Option<Vec<Completion>>, String> {
    let ticket = latest_only.then(|| COMPLETIONS.arrive());
    let library = state.library.clone();
    blocking(move || {
        on_library(&library, move |l| {
            if ticket.is_some_and(|t| !COMPLETIONS.is_newest(t)) {
                return Ok(None);
            }
            Ok(Some(completions::completions(l, &field, &typed, limit)?))
        })
    })
    .await
}

/// What the editor shows for these Songs.
#[tauri::command]
pub async fn tags_editor_view(songs: Vec<SongId>, state: Shared<'_>) -> Result<EditorView, String> {
    let library = state.library.clone();
    blocking(move || on_library(&library, move |l| tag_editor::editor_view(l, &songs))).await
}

/// Saves the editor's changes to every Song of `request`, file by file. `continues`
/// marks a follow-up of the last save (its conflicts answered): Undo then undoes both.
#[tauri::command]
pub async fn tags_save(
    request: EditRequest,
    cover: Option<CoverInput>,
    continues: Option<bool>,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<SaveSummary, String> {
    let library = state.library.clone();
    blocking(move || {
        let mut request = request;
        request.cover = cover.map(CoverInput::into_edit).transpose()?;
        let plan = on_library(&library, move |l| tag_editor::plan_edit(l, request))?;
        run(&library, &app, plan, continues.unwrap_or(false))
    })
    .await
}

/// How many Songs the last edit saved, if it can be undone.
#[tauri::command]
pub fn tags_last_edit() -> Option<usize> {
    LAST_EDIT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|u| u.songs.len())
}

/// **Undo**: writes the previous values of the last edit back.
#[tauri::command]
pub async fn tags_undo(app: AppHandle, state: Shared<'_>) -> Result<SaveSummary, String> {
    let library = state.library.clone();
    blocking(move || {
        let undo = LAST_EDIT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .ok_or("there is no edit to undo")?;
        let plan = on_library(&library, move |l| tag_editor::plan_undo(l, &undo))?;
        let summary = run(&library, &app, plan, false);
        // Undoing an Undo isn't offered.
        *LAST_EDIT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        summary
    })
    .await
}

/// **Retry write** for a failed write in the Housekeeping Crate.
#[tauri::command]
pub async fn crate_retry_write(
    failure: i64,
    allow_downloads: bool,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<SaveSummary, String> {
    let library = state.library.clone();
    blocking(move || {
        let plan = on_library(&library, move |l| {
            tag_editor::plan_retry(l, failure, allow_downloads)
        })?;
        let summary = run(&library, &app, plan, false)?;
        let _ = app.emit("crate-changed", ());
        Ok(summary)
    })
    .await
}

/// **Pick the spelling to keep** for a spelling-variant item in the Housekeeping Crate.
#[tauri::command]
pub async fn crate_pick_spelling(
    subject: String,
    spelling: String,
    allow_downloads: bool,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<SaveSummary, String> {
    let library = state.library.clone();
    blocking(move || {
        let plan = on_library(&library, move |l| {
            tag_editor::plan_spelling(l, &subject, &spelling, allow_downloads)
        })?;
        run(&library, &app, plan, false)
    })
    .await
}

/// **Never split this value**: a Split Exception for the whole Library.
#[tauri::command]
pub async fn tags_never_split(
    field: String,
    value: String,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<bool, String> {
    let library = state.library.clone();
    let added = blocking(move || {
        on_library(&library, move |l| {
            Ok(facets::add_split_exception(l, &field, &value)?)
        })
    })
    .await?;
    let _ = app.emit("songs-changed", ());
    let _ = app.emit("crate-changed", ());
    Ok(added)
}

/// **Separator for this Song…**: the Song's own Separators for `field`, or with `None`
/// the Library's again.
#[tauri::command]
pub async fn tags_set_song_separators(
    song: SongId,
    field: String,
    separators: Option<Vec<String>>,
    app: AppHandle,
    state: Shared<'_>,
) -> Result<(), String> {
    let library = state.library.clone();
    blocking(move || {
        on_library(&library, move |l| {
            let list: Option<Vec<&str>> = separators
                .as_ref()
                .map(|s| s.iter().map(String::as_str).collect());
            Ok(facets::set_song_separators(
                l,
                song,
                &field,
                list.as_deref(),
            )?)
        })
    })
    .await?;
    let _ = app.emit("songs-changed", ());
    let _ = app.emit("crate-changed", ());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png() -> Vec<u8> {
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/32x32.png")).unwrap()
    }

    #[test]
    fn a_save_names_the_songs_and_covers_it_changed() {
        let (a, b) = (SongId(uuid::Uuid::nil()), SongId(uuid::Uuid::max()));
        let changed = SongsChanged {
            songs: vec![a, b],
            covers: vec![b],
        };
        assert_eq!(
            serde_json::to_value(&changed).unwrap(),
            serde_json::json!({
                "songs": [a.0.to_string(), b.0.to_string()],
                "covers": [b.0.to_string()],
            })
        );
    }

    #[test]
    fn a_pasted_image_is_checked_like_a_chosen_file() {
        let pasted = CoverInput::Pasted {
            data: BASE64.encode(png()),
        };
        assert_eq!(pasted.into_edit().unwrap(), CoverEdit::Replace(png()));

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("cover.png");
        std::fs::write(&file, png()).unwrap();
        assert_eq!(
            CoverInput::Replace { path: file }.into_edit().unwrap(),
            CoverEdit::Replace(png())
        );

        let text = CoverInput::Pasted {
            data: BASE64.encode("not a picture"),
        };
        assert!(text.into_edit().unwrap_err().contains("isn't a picture"));
        let chosen_text = dir.path().join("notes.png");
        std::fs::write(&chosen_text, "not a picture").unwrap();
        assert!(
            CoverInput::Replace { path: chosen_text }
                .into_edit()
                .unwrap_err()
                .contains("isn't a picture")
        );
        let mut huge = png();
        huge.resize(write::MAX_COVER_BYTES + 1, 0);
        let too_big = CoverInput::Pasted {
            data: BASE64.encode(huge),
        };
        assert!(too_big.into_edit().unwrap_err().contains("too large"));
        let garbled = CoverInput::Pasted { data: "%%%".into() };
        assert!(garbled.into_edit().is_err());
    }
}
