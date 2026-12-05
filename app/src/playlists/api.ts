// Typed wrappers over the Playlist commands in app/src-tauri/src/playlists.rs.
import { invoke } from '@tauri-apps/api/core'
import type { QueueView, SongRow } from '../api'

/** One item of the Playlists sidebar: a folder's folders come first, then its Playlists. */
export type PlaylistNode =
  | { type: 'folder'; id: string; name: string; children: PlaylistNode[] }
  | { type: 'playlist'; id: string; name: string; kind: 'manual' | 'smart'; imported: boolean; songs: number }

export type SortColumn = 'title' | 'artist' | 'album' | 'time' | 'file'
/** A view-only sort of a Playlist. */
export type Sort = { column: SortColumn; descending: boolean }

export type PlaylistEntry = {
  /** Its place in the hand order. */
  position: number
  song: SongRow
}

export type PlaylistView = {
  id: string
  name: string
  kind: 'manual' | 'smart'
  /** `user` or `imported:<rel_path>`. */
  source: string
  /** The folders it is in, outermost first: [id, name]. */
  folders: [string, string][]
  canRestore: boolean
  entries: PlaylistEntry[]
}

export type Duplicates = 'ask' | 'addAnyway' | 'skip'
export type AddOutcome = { outcome: 'added'; added: number } | { outcome: 'alreadyThere'; songs: string[] }

/** What a deletion changed; handed back unchanged to undo it. */
export type Deleted = { readonly library: string } & Record<string, unknown>
export type FolderDeletion = 'moveContentsOut' | 'deleteEverything'

export const playlistTree = () => invoke<PlaylistNode[]>('playlist_tree')
export const playlistView = (id: string, sort: Sort | null) => invoke<PlaylistView>('playlist_view', { id, sort })
export const createPlaylist = (folder: string | null, name: string, songs: string[] = []) =>
  invoke<string>('playlist_create', { folder, name, songs })
export const createFolder = (parent: string | null, name: string) =>
  invoke<string>('playlist_create_folder', { parent, name })
export const renamePlaylist = (id: string, name: string) => invoke<void>('playlist_rename', { id, name })
export const renameFolder = (id: string, name: string) => invoke<void>('playlist_rename_folder', { id, name })
export const movePlaylist = (id: string, folder: string | null, index: number) =>
  invoke<void>('playlist_move', { id, folder, index })
export const moveFolder = (id: string, parent: string | null, index: number) =>
  invoke<void>('playlist_move_folder', { id, parent, index })
export const addSongs = (id: string, songs: string[], duplicates: Duplicates) =>
  invoke<AddOutcome>('playlist_add', { id, songs, duplicates })
export const removeEntries = (id: string, positions: number[]) =>
  invoke<void>('playlist_remove_entries', { id, positions })
export const moveEntries = (id: string, positions: number[], before: number) =>
  invoke<void>('playlist_move_entries', { id, positions, before })
export const applyOrder = (id: string, sort: Sort) => invoke<void>('playlist_apply_order', { id, sort })
export const restoreOrder = (id: string) => invoke<void>('playlist_restore_order', { id })
export const deletePlaylist = (id: string) => invoke<Deleted>('playlist_delete', { id })
export const deleteFolder = (id: string, how: FolderDeletion) => invoke<Deleted>('playlist_delete_folder', { id, how })
export const undoDelete = (deleted: Deleted) => invoke<void>('playlist_undo_delete', { deleted })
export const playPlaylist = (id: string, sort: Sort | null, start: number, shuffle: boolean) =>
  invoke<QueueView>('playlist_play', { id, sort, start, shuffle })
export const playFolder = (id: string, shuffle: boolean) => invoke<QueueView>('playlist_play_folder', { id, shuffle })
export const playlistFromQueue = (name: string, folder: string | null = null) =>
  invoke<string>('playlist_from_queue', { name, folder })
/** The cover Songs of these Playlists, for their cards' collages (app/src-tauri/src/playlist_covers.rs). */
export type PlaylistCovers = { id: string; covers: string[] }
export const playlistCovers = (ids: string[]) => invoke<PlaylistCovers[]>('playlist_covers', { ids })
export const exportPlaylist = (id: string, path: string) => invoke<void>('playlist_export', { id, path })
export const exportFolder = (id: string, dir: string) => invoke<string>('playlist_export_folder', { id, dir })
export const exportFolderCombined = (id: string, path: string, keepDuplicates: boolean) =>
  invoke<void>('playlist_export_folder_combined', { id, path, keepDuplicates })
