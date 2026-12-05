// The tag editor's save, as a flow other places can run too (docs/spec/tag-editing.md):
// ask before downloading cloud-only files, write file by file through `tags_save` (its
// write guard; failures go to the Housekeeping Crate's Problems), ask which value wins
// where a file changed on disk meanwhile, and end with the summary toast and its Undo.
// The tag editor shows the prompts (SavePrompts.tsx) in its own dialog; `saveEdits` opens them in the
// shared dialog, for edits made elsewhere (accepting online suggestions in the Crate).
import { createElement } from 'react'
import type { ReactElement } from 'react'
import { openDialog, showToast } from '../playlists/store'
import * as tags from './api'
import type { CoverArg, FieldChange, Resolution, SaveSummary } from './api'
import { CloudPrompt, ConflictsPrompt } from './SavePrompts'

/** Adds the counts of a follow-up save (after conflicts were answered) to a summary. */
export function mergeSummaries(a: SaveSummary, b: SaveSummary): SaveSummary {
  return {
    saved: a.saved + b.saved,
    unchanged: a.unchanged + b.unchanged,
    skipped: [...a.skipped, ...b.skipped],
    conflicts: b.conflicts,
    failed: [...a.failed, ...b.failed],
  }
}

/** Puts the last edit back; the result goes to the toast. */
export async function undoLastEdit() {
  try {
    showToast(`Undone · ${tags.summaryText(await tags.undo())}`)
  } catch (e) {
    showToast(`Couldn't undo: ${e}`)
  }
}

/** The summary toast that ends a save, with Undo when anything was saved. */
export function toastSummary(summary: SaveSummary) {
  showToast(tags.summaryText(summary), summary.saved > 0 ? undoLastEdit : undefined)
}

/** One save: these changes (and cover) to these Songs. */
export type SaveEdit = { request: { songs: string[]; changes: FieldChange[] }; cover: CoverArg | null }

function askInDialog<T>(render: (answer: (value: T) => void) => ReactElement): Promise<T> {
  return new Promise((resolve) => {
    openDialog((close) =>
      render((value) => {
        close()
        resolve(value)
      }),
    )
  })
}

/**
 * Saves several edits (each its own changes to its own Songs) as the tag editor saves
 * one: asks first when cloud-only files would be downloaded, then writes each in turn
 * through `tags_save` as one edit Undo puts back, asks about fields changed on disk, and
 * ends with the summary toast. Resolves with the summary, or null when the user went
 * back before anything was written. A refused save (a read-only Library) rejects.
 */
export async function saveEdits(edits: SaveEdit[]): Promise<SaveSummary | null> {
  const songs = [...new Set(edits.flatMap((e) => e.request.songs))]
  if (songs.length === 0) return null
  const view = await tags.editorView(songs)
  let allowDownloads = false
  if (view.cloudOnly > 0) {
    const answer = await askInDialog<boolean | null>((onAnswer) =>
      createElement(CloudPrompt, { files: view.cloudOnly, bytes: view.cloudOnlyBytes, onAnswer }),
    )
    if (answer === null) return null
    allowDownloads = answer
  }

  let summary: SaveSummary = { saved: 0, unchanged: 0, skipped: [], conflicts: [], failed: [] }
  let first = true
  const write = async (edit: SaveEdit, only: string[], resolutions: Resolution[]) => {
    const done = await tags.save(
      { songs: only, changes: edit.request.changes, allowDownloads, resolutions },
      edit.cover,
      !first,
    )
    first = false
    const conflicts = [...summary.conflicts, ...done.conflicts]
    summary = { ...mergeSummaries(summary, done), conflicts }
  }
  for (const edit of edits) await write(edit, edit.request.songs, [])

  if (summary.conflicts.length > 0) {
    const reports = summary.conflicts
    const resolutions = await askInDialog<Resolution[] | null>((onAnswer) =>
      createElement(ConflictsPrompt, { reports, onAnswer }),
    )
    if (resolutions) {
      summary = { ...summary, conflicts: [] }
      const conflicting = new Set(reports.map((r) => r.song))
      for (const edit of edits) {
        const only = edit.request.songs.filter((s) => conflicting.has(s))
        if (only.length === 0) continue
        await write(
          edit,
          only,
          resolutions.filter((r) => only.includes(r.song)),
        )
      }
    }
  }
  toastSummary(summary)
  return summary
}
