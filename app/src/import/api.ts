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
  /** The destination the user typed for it, if any (root-relative). */
  destination: string | null
  /** Where it goes when organized (root-relative), " (2)" added if the name is taken,
   * with the extension of the format it is converted to. */
  planned: string
  /** A number was added to `planned` because the name is taken. */
  renamed: boolean
  /** How it was chosen to be stored: 'keep' or a format; null for the page's default. */
  convertTo: StoreAs | null
  /** How it will be stored: 'keep' or the format it will be converted to. */
  storeAs: StoreAs
  /** The formats it can be converted to on this device (none unless it is lossless). */
  convertOptions: ConvertFormat[]
  /** Uncompressed audio (WAV, AIFF): FLAC is suggested. */
  uncompressed: boolean
  suggestions: StagedSuggestion[]
}

/** The pattern files are organized with. */
export type PatternView = {
  template: string
  compilations: string
  /** The pattern in plain words. */
  words: string
  source: 'learned' | 'fallback' | 'custom'
  /** Songs looked at to learn it, and how many it fits. */
  checked: number
  explained: number
  confidence: number
  learnedTemplate: string
}

/** A format files can be converted to on Import. */
export type ConvertFormat = 'flac' | 'aac' | 'alac'
export type StoreAs = 'keep' | ConvertFormat

/** The page's conversion settings. */
export type Conversion = {
  /** How uncompressed files are stored unless chosen per file. */
  uncompressed: StoreAs
  aacKbps: number
}

export type ImportView = {
  files: StagedFile[]
  readOnly: boolean
  rootFolder: string
  pattern: PatternView
  conversion: Conversion
  /** The formats this device converts to. */
  formats: ConvertFormat[]
  /** The AAC bit rates offered on this device, in kbps (none where AAC isn't). */
  aacBitRates: number[]
}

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
  /** The format it was converted to ('FLAC', 'AAC', 'ALAC'), if it was. */
  converted: string | null
  original: string | null
}

export type Skipped = { file: string; name: string; reason: string }

export type ImportReport = {
  imported: Imported[]
  skipped: Skipped[]
  failed: Skipped[]
  /** The user cancelled it; the files not done stay staged. */
  cancelled: boolean
}

export type Trashed = { moved: number; failed: { path: string; reason: string }[] }

export type LookedUp = { suggestions: number; tooLittle: number }

export type ImportProgress = {
  done: number
  total: number
  /** The file being converted, and how far (0 to 1). */
  converting: string | null
  fraction: number | null
}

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
/** Where one file goes (root-relative), or null for where the pattern puts it. */
export const setDestination = (file: string, destination: string | null) =>
  invoke<void>('import_set_destination', { file, destination })
/** The library's own pattern, or null to go back to the learned one. */
export const setPattern = (template: string | null, compilations: string | null) =>
  invoke<void>('import_set_pattern', { template, compilations })
export const setConvertTo = (files: string[], choice: StoreAs | null) =>
  invoke<void>('import_set_convert_to', { files, choice })
export const setConversion = (conversion: Conversion) => invoke<void>('import_set_conversion', { conversion })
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
/** `organize`: where the pattern puts each file; else into `folder` (absolute, inside the
 * Root Folder; null for the Root Folder itself). */
export const run = (folder: string | null, organize: boolean) => invoke<ImportReport>('import_run', { folder, organize })
/** Stops the running Import after the file being copied, or partway through a conversion. */
export const cancel = () => invoke<void>('import_cancel')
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
