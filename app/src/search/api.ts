// Typed wrappers over the search command (app/src-tauri/src/search.rs).
import { invoke } from '@tauri-apps/api/core'
import type { QueueView, SongRow } from '../api'

export type ArtistMatch = { name: string }
export type AlbumMatch = { title: string; albumArtist: string }
/** Best first; `more` when more matched than were asked for. */
export type Matches<T> = { items: T[]; more: boolean }

export type SearchView = {
  /** Best first, whatever their status: Missing and unimportable Songs too. */
  songs: SongRow[]
  moreSongs: boolean
  artists: Matches<ArtistMatch>
  albums: Matches<AlbumMatch>
  /** When nothing matched: a respelt query that finds something, in the Library's spelling. */
  suggestion: string | null
}

export type Limits = { songs: number; artists: number; albums: number }

/**
 * Searches the open Library. With `latestOnly`, a search overtaken by a newer
 * `latestOnly` one before it could run answers null.
 */
export const searchLibrary = (query: string, limits: Limits, latestOnly: boolean) =>
  invoke<SearchView | null>('search_library', { query, limits, latestOnly })

/** Play: replaces the Queue with these Songs, started from the search, from `start`. */
export const playSearch = (songs: string[], start: number, query: string) =>
  invoke<QueueView>('queue_play', { songs, start, source: { kind: 'search', query } })
