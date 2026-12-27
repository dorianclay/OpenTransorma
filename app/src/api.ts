// Typed wrappers over the Tauri commands and events in app/src-tauri/src/lib.rs.
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

// ---- The Library ----

/** How far tag reading has got (the `tag-progress` event). */
export type TagProgress = {
  total: number
  done: number
  read: number
  unimportable: number
  deferred: number
  failed: number
  cloudOnly: number
}

export type Activity = { kind: 'idle' } | { kind: 'scanning' } | { kind: 'readingTags'; progress: TagProgress }

export type ReadOnly =
  | { reason: 'newerSchema'; found: number }
  | { reason: 'openElsewhere'; deviceName: string }
  | { reason: 'leaseLost'; deviceName: string }

export type Divergence = {
  expectedGeneration: number
  theirs: { path: string; generation: number; writtenAt: number | null } | null
  conflictedCopies: number
}

/** What the user should see about the Library (the `library-status` event). */
export type LibraryStatus =
  | { state: 'starting' }
  | { state: 'noLibrary' }
  | { state: 'opening'; rootFolder: string }
  | {
      state: 'leaseHeld'
      rootFolder: string
      deviceName: string
      heartbeatAt: number
      probablyStale: boolean
      waiting: boolean
    }
  | {
      state: 'open'
      libraryId: string
      rootFolder: string
      readOnly: ReadOnly | null
      divergence: Divergence | null
      activity: Activity
    }
  | { state: 'failed'; rootFolder: string | null; message: string }

export type LeaseChoice = 'openReadOnly' | 'wait' | 'takeOver' | 'cancel'
export type DivergenceAnswer = 'keepMine' | 'keepTheirs'

export type SongStatus = 'present' | 'missing' | 'unresolved' | 'unimportable'

/** A Song as the Files view lists it. */
export type SongRow = {
  id: string
  /** Relative to the Root Folder, `/`-separated. */
  relPath: string
  title: string | null
  artist: string | null
  album: string | null
  durationMs: number | null
  status: SongStatus
  cloudOnly: boolean
  tagsState: 'read' | 'pending' | 'stale'
}

/** A folder inside another, with its song count (its subfolders included). */
export type Subfolder = { name: string; songs: number }
/** One folder of the Files tree: `count` includes subfolders, `files` doesn't. */
export type FolderListing = { rootName: string; count: number; subfolders: Subfolder[]; files: number }

export const coreVersion = () => invoke<string>('core_version')
export const libraryStatus = () => invoke<LibraryStatus>('library_status')
export const openLibraryFolder = (path: string) => invoke<void>('open_library_folder', { path })
export const answerLease = (choice: LeaseChoice) => invoke<void>('answer_lease', { choice })
export const answerDivergence = (answer: DivergenceAnswer) => invoke<void>('answer_divergence', { answer })
/** Walk the Root Folder again and read changed Tags; progress arrives as `library-status`. */
export const rescan = () => invoke<void>('rescan')
export const folderListing = (folder: string) => invoke<FolderListing>('folder_listing', { folder })
/** Songs directly in a folder (not its subfolders), a page at a time. */
export const folderPage = (folder: string, offset: number, limit: number) =>
  invoke<SongRow[]>('folder_page', { folder, offset, limit })
/** A song's folder and position among the songs directly in it, or null if it is gone. */
export const filePosition = (song: string) =>
  invoke<{ folder: string; index: number } | null>('file_position', { song })

// ---- The Queue ----

export type QueueStatus = 'stopped' | 'playing' | 'paused' | 'downloading'
export type Repeat = 'off' | 'all' | 'one'

export type QueueEntry = {
  id: string
  song: string
  artist: string | null
  origin: { type: 'user' } | { type: 'source'; from: { kind: string } & Record<string, unknown> }
  flag?: 'missing'
}

export type QueueView = {
  entries: QueueEntry[]
  currentIndex: number | null
  repeat: Repeat
  shuffle: boolean
  canUndo: boolean
  status: QueueStatus
  positionMs: number
  /** The current Song's details. */
  current: SongRow | null
}

/** Emitted as the `queue-event` Tauri event. */
export type QueueEvent =
  | { type: 'changed' }
  | { type: 'replaced' }
  | { type: 'nowPlaying'; entry: string; song: string }
  | { type: 'downloading'; entry: string; song: string }
  | { type: 'skipped'; entry: string; song: string; reason: { type: string; message?: string } }
  | { type: 'endOfQueue' }

export const queueState = () => invoke<QueueView>('queue_state')
/** Play from the Files view: the whole folder, in the order shown, from `index`. */
export const queuePlayFolder = (folder: string, index: number) =>
  invoke<QueueView>('queue_play_folder', { folder, index })
/** Play: replaces the Queue with these Songs, from `start`; `source` says where they came from. */
export const queuePlay = (songs: string[], start: number, source: { kind: 'songs' } | { kind: 'search'; query: string }) =>
  invoke<QueueView>('queue_play', { songs, start, source })
export const queuePlayNext = (songs: string[]) => invoke<QueueView>('queue_play_next', { songs })
export const queueAdd = (songs: string[]) => invoke<QueueView>('queue_add', { songs })
export const queueNext = () => invoke<QueueView>('queue_next')
export const queuePrevious = () => invoke<QueueView>('queue_previous')
export const queuePause = () => invoke<QueueView>('queue_pause')
export const queueResume = () => invoke<QueueView>('queue_resume')
export const queueSetShuffle = (on: boolean) => invoke<QueueView>('queue_set_shuffle', { on })
export const queueSetRepeat = (repeat: Repeat) => invoke<QueueView>('queue_set_repeat', { repeat })
export const queueUndo = () => invoke<QueueView>('queue_undo')
/** Plays an entry, played or not. */
export const queueJumpTo = (entry: string) => invoke<QueueView>('queue_jump_to', { entry })
export const queueRemove = (entry: string) => invoke<QueueView>('queue_remove', { entry })
/** Moves an entry to `to`, its index in the Queue after the move. */
export const queueMove = (entry: string, to: number) => invoke<QueueView>('queue_move', { entry, to })

// ---- Now playing ----

/** A Song with everything the now-playing panel links to. */
export type SongDetails = {
  song: SongRow
  /** Named the way their pages are. */
  artists: string[]
  /** Null for Singles & Loose Tracks. */
  album: { title: string; albumArtist: string } | null
  genres: string[]
  styles: string[]
  tags: { field: string; values: string[] }[]
}

export const songsById = (ids: string[]) => invoke<SongRow[]>('songs_by_id', { ids })
export const songDetails = (id: string) => invoke<SongDetails | null>('song_details', { id })
/** Shows a Song's file in Finder, Explorer or the file manager. */
export const revealSong = (id: string) => invoke<null>('reveal_song', { id })
/** The artwork embedded in a Song's file; empty when there is none to show. */
export const songArtwork = (id: string) => invoke<ArrayBuffer>('song_artwork', { id })

// ---- The player ----

export type PlayState = 'stopped' | 'playing' | 'paused'

export type PlayerStatus = {
  state: PlayState
  path: string | null
  positionMs: number
  durationMs: number | null
  /** 0 to 1, linear. */
  volume: number
  /** The chosen output device's id; null follows the system default. */
  outputDevice: string | null
}

export type OutputDevice = {
  id: string
  name: string
  isDefault: boolean
}

/** Emitted as the `player-event` Tauri event. */
export type PlayerEvent =
  | { type: 'started'; path: string }
  | { type: 'ended'; path: string }
  | { type: 'advanced'; from: string; path: string }
  | { type: 'failed'; path: string; message: string }
  | { type: 'outputChanged'; device: OutputDevice }
  | { type: 'outputLost'; message: string }
  /** The chosen device couldn't be opened (or didn't open in time); playback carries on where it was. */
  | { type: 'outputFailed'; device: OutputDevice; message: string }

export const seek = (positionMs: number) => invoke<PlayerStatus>('seek', { positionMs })
export const setVolume = (volume: number) => invoke<PlayerStatus>('set_volume', { volume })
export const saveVolume = (volume: number) => invoke<void>('save_volume', { volume })
export const outputDevices = () => invoke<OutputDevice[]>('output_devices')
export const setOutputDevice = (id: string | null) => invoke<PlayerStatus>('set_output_device', { id })
export const playerStatus = () => invoke<PlayerStatus>('player_status')

// ---- Events ----

/** After a tag save: the Songs written, and those whose front cover changed. */
export type SongsChanged = { songs: string[]; covers: string[] }

type Events = {
  'library-status': LibraryStatus
  'tag-progress': TagProgress
  'songs-changed': SongsChanged | null
  'queue-event': QueueEvent
  'player-event': PlayerEvent
  'playlists-changed': null
  /** Online lookup's stored suggestions changed (app/src-tauri/src/lookup.rs). */
  'lookup-suggestions-changed': null
  /** Online lookup's worker changed what it is doing: read `lookup_status` again. */
  'lookup-status': unknown
}

/**
 * Listens to a Tauri event until the returned function is called. Safe to call
 * from an effect: unlistening before `listen` resolves still unlistens.
 */
export function on<K extends keyof Events>(name: K, handler: (payload: Events[K]) => void): () => void {
  let stop: (() => void) | null = null
  let stopped = false
  listen<Events[K]>(name, (e) => handler(e.payload)).then(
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
