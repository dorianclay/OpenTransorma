// Typed wrappers over the Import commands in app/src-tauri/src/import.rs
// (docs/spec/import.md).
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { SongRow } from '../api'
import type { CoverArg, EditRequest, EditorView, SaveSummary } from '../tags/api'
import type { SuggestionField } from '../lookup/api'

export type Duplicate = 'skip' | 'replace' | 'keepBoth'

export type UnimportableCause = 'not_audio' | 'empty' | 'damaged' | 'unsupported' | 'protected'

export type StagedSuggestion = {
  field: SuggestionField
  current: string[]
  /** For COVER, the image's SHA-256 in this device's lookup cache. */
  suggested: string[]
  source: 'musicBrainz' | 'coverArtArchive' | 'discogs'
  releaseTitle: string
  confidence: number
  mediaType: string | null
}

/** One staged file on the Import page. */
export type StagedFile = {
  id: string
  name: string
  original: string | null
  /** Neither its copy nor its original can be found. */
  originalGone: boolean
  /** It has its own copy, with edits. */
  edited: boolean
  title: string | null
  artist: string | null
  album: string | null
  durationMs: number | null
  format: string
  /** Checklist fields it leaves empty. */
  gaps: string[]
  loose: boolean
  problem: { cause: UnimportableCause; detail: string } | null
  readOnlyTags: boolean
  /** Songs that already have its audio. */
  duplicates: SongRow[]
  duplicate: Duplicate
  destination: string | null
  convertTo: string | null
  suggestions: StagedSuggestion[]
}

export type ImportView = { files: StagedFile[]; readOnly: boolean; rootFolder: string }

export type AddReport = {
  added: string[]
  already: number
  inRootFolder: number
  notAudio: number
  failed: { path: string; reason: string }[]
}

export type Imported = {
  file: string
  name: string
  relPath: string
  song: string
  replaced: boolean
  note: string | null
  original: string | null
}

export type Skipped = { file: string; name: string; reason: string }

export type ImportReport = { imported: Imported[]; skipped: Skipped[]; failed: Skipped[] }

export type Trashed = { moved: number; failed: { path: string; reason: string }[] }

export type LookedUp = { suggestions: number; tooLittle: number }

export type ImportProgress = { done: number; total: number }

export const view = () => invoke<ImportView>('import_view')
export const count = () => invoke<number>('import_count')
export const add = (paths: string[]) => invoke<AddReport>('import_add', { paths })
/** A dropped file of which only the contents came (no path). */
export const addContents = (name: string, bytes: ArrayBuffer) =>
  invoke<AddReport>('import_add_contents', bytes, { headers: { 'x-file-name': encodeURIComponent(name) } })
/** The paths of the items just dropped, when the system tells (macOS); else null. */
export const droppedPaths = (names: string[]) => invoke<string[] | null>('import_dropped_paths', { names })
export const remove = (files: string[]) => invoke<number>('import_remove', { files })
export const setDuplicate = (files: string[], duplicate: Duplicate) =>
  invoke<void>('import_set_duplicate', { files, duplicate })
export const editorView = (files: string[]) => invoke<EditorView>('import_editor_view', { files })
export const save = (request: EditRequest, cover: CoverArg | null) =>
  invoke<SaveSummary>('import_save', {
    request,
    cover: cover?.op === 'pasted' ? { op: 'pasted', data: cover.data } : cover,
  })
export const lookUp = (files: string[]) => invoke<LookedUp>('import_look_up', { files })
export const accept = (file: string, fields: SuggestionField[]) =>
  invoke<SaveSummary>('import_accept', { file, fields })
export const dismiss = (file: string, fields: SuggestionField[]) => invoke<void>('import_dismiss', { file, fields })
export const suggestionCover = (sha: string) => invoke<ArrayBuffer>('import_suggestion_cover', { sha })
/** `folder`: absolute, inside the Root Folder; null for the Root Folder itself. */
export const run = (folder: string | null) => invoke<ImportReport>('import_run', { folder })
export const trashOriginals = () => invoke<Trashed>('import_trash_originals')

/** Calls `handler` on `import-changed` (or `import-progress`) until the returned function is called. */
export function onEvent<T>(name: 'import-changed' | 'import-progress', handler: (payload: T) => void): () => void {
  let stop: (() => void) | null = null
  let stopped = false
  listen<T>(name, (e) => handler(e.payload)).then(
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
