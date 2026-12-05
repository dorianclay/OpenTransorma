// Typed wrappers over the tag editor's commands in app/src-tauri/src/tag_editor.rs.
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

export type EditorSong = {
  id: string
  relPath: string
  title: string | null
  cloudOnly: boolean
  /** Why it won't be written (Missing, unresolved), if so. */
  blocked: string | null
}

export type EditorField = {
  field: string
  common: boolean
  /** Shown as chips. */
  multi: boolean
  /** Null when the selected Songs differ (‹keep›). */
  values: string[] | null
  /** The values as the files hold them, when every Song agrees. */
  raw: string[] | null
  /** Every value any Song has, for "remove from all". */
  allValues: string[]
  /** The Library has values to suggest while it is typed in. */
  completes: boolean
}

/** A value the Library has for a field, and how many Songs use it. */
export type Completion = { value: string; songs: number }

export type FieldSeparators = { field: string; library: string[]; song: string[] | null }

export type EditorView = {
  songs: EditorSong[]
  fields: EditorField[]
  cloudOnly: number
  cloudOnlyBytes: number
  separators: FieldSeparators[]
}

export type FieldChange =
  | { op: 'set'; field: string; values: string[]; shown?: string[] | null }
  | { op: 'add'; field: string; value: string }
  | { op: 'remove'; field: string; value: string }
  | { op: 'rename'; field: string; to: string }

export type Keep = 'mine' | 'theirs'
export type Resolution = { song: string; field: string; keep: Keep }

export type EditRequest = {
  songs: string[]
  changes: FieldChange[]
  allowDownloads: boolean
  resolutions: Resolution[]
}

/** A new front cover: a chosen image file, a pasted image (base64, with its type and size), or none. */
export type CoverInput =
  | { op: 'replace'; path: string }
  | { op: 'pasted'; data: string; type: string; size: number }
  | { op: 'remove' }

/** A cover as `tags_save` takes it: a pasted image's bytes only (as online lookup's accept gives one). */
export type CoverArg = { op: 'replace'; path: string } | { op: 'pasted'; data: string } | { op: 'remove' }

const coverArg = (cover: CoverArg | null): CoverArg | null =>
  cover?.op === 'pasted' ? { op: 'pasted', data: cover.data } : cover

export type Conflict = { field: string; onDisk: string[]; shown: string[]; mine: string[] }

export type SongResult =
  | { kind: 'saved' }
  | { kind: 'unchanged' }
  | { kind: 'skipped'; reason: string }
  | { kind: 'conflict'; conflicts: Conflict[] }
  | { kind: 'failed'; reason: string }

export type SongReport = { song: string; relPath: string; title: string | null; result: SongResult }

export type SaveSummary = {
  saved: number
  unchanged: number
  skipped: SongReport[]
  conflicts: SongReport[]
  failed: SongReport[]
}

export type SaveProgress = { done: number; total: number }

/**
 * The Library's values for `field` matching `typed` (prefix first, then word-prefix,
 * most used first). With nothing typed, only gets them ready. `latestOnly`: skipped,
 * answering null, if a newer such request overtook it.
 */
export const completions = (field: string, typed: string, limit: number, latestOnly: boolean) =>
  invoke<Completion[] | null>('tags_completions', { field, typed, limit, latestOnly })
export const editorView = (songs: string[]) => invoke<EditorView>('tags_editor_view', { songs })
/** `continues`: a follow-up of the last save (conflicts answered), undone with it. */
export const save = (request: EditRequest, cover: CoverArg | null, continues = false) =>
  invoke<SaveSummary>('tags_save', { request, cover: coverArg(cover), continues })
/** How many Songs the last edit saved, if it can be undone. */
export const lastEdit = () => invoke<number | null>('tags_last_edit')
export const undo = () => invoke<SaveSummary>('tags_undo')
export const neverSplit = (field: string, value: string) => invoke<boolean>('tags_never_split', { field, value })
/** The Song's own Separators for `field`; null goes back to the Library's. */
export const setSongSeparators = (song: string, field: string, separators: string[] | null) =>
  invoke<void>('tags_set_song_separators', { song, field, separators })
/** **Retry write** for a failed write in the Housekeeping Crate (by its id). */
export const retryWrite = (failure: number, allowDownloads: boolean) =>
  invoke<SaveSummary>('crate_retry_write', { failure, allowDownloads })
/** **Pick the spelling to keep** for a spelling-variant item. */
export const pickSpelling = (subject: string, spelling: string, allowDownloads: boolean) =>
  invoke<SaveSummary>('crate_pick_spelling', { subject, spelling, allowDownloads })

/** Follows a save's progress until the returned function is called. */
export function onSaveProgress(handler: (p: SaveProgress) => void): () => void {
  let stop: (() => void) | null = null
  let stopped = false
  listen<SaveProgress>('tag-save-progress', (e) => handler(e.payload)).then(
    (unlisten) => {
      if (stopped) unlisten()
      else stop = unlisten
    },
    () => {},
  )
  return () => {
    stopped = true
    stop?.()
  }
}

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`

/** "498 saved · 2 failed: *reason*", as the spec words a bulk save's summary. */
export function summaryText(s: SaveSummary): string {
  const parts: string[] = []
  if (s.saved > 0) parts.push(`${s.saved} saved`)
  if (s.unchanged > 0) parts.push(`${s.unchanged} already up to date`)
  const reasons = (reports: SongReport[]) => {
    const all = reports.map((r) => (r.result.kind === 'failed' || r.result.kind === 'skipped' ? r.result.reason : ''))
    const unique = [...new Set(all.filter(Boolean))]
    return unique.length === 1 ? `: ${unique[0]}` : ''
  }
  if (s.failed.length > 0) parts.push(`${s.failed.length} failed${reasons(s.failed)}`)
  if (s.skipped.length > 0) parts.push(`${s.skipped.length} skipped${reasons(s.skipped)}`)
  if (s.conflicts.length > 0) parts.push(`${s.conflicts.length} changed on disk, not saved`)
  return parts.join(' · ') || 'Nothing to save'
}

/** "1.9 GB". */
export function formatSize(bytes: number): string {
  const units = ['bytes', 'KB', 'MB', 'GB', 'TB']
  let size = bytes
  let unit = 0
  while (size >= 1000 && unit < units.length - 1) {
    size /= 1000
    unit++
  }
  const shown = unit === 0 ? String(size) : size.toFixed(size < 10 ? 1 : 0)
  return `${shown} ${units[unit]}`
}

/** "312 files (1.9 GB)". */
export function filesAndSize(files: number, bytes: number): string {
  return `${plural(files, 'file')} (${formatSize(bytes)})`
}
