// Typed wrappers over the Browse commands in app/src-tauri/src/browse.rs.
import { invoke } from '@tauri-apps/api/core'
import type { QueueView, SongDetails, SongRow } from '../api'
import type { Entity } from '../menus/items'

export type Grid = 'artists' | 'albums' | 'genres' | 'styles'
/** A Genre or a Style. */
export type Tagged = 'genre' | 'style'

/** An Artist, Genre or Style, or an Album (which has `albumArtist`, `year` and `cover`). */
export type Tile = {
  name: string
  key: string
  albumArtist: string | null
  year: number | null
  songs: number
  /** The Song whose embedded artwork stands for the Album. */
  cover: string | null
}

export type Home = { recentlyAdded: Tile[]; recentlyPlayed: Tile[]; genres: Tile[] }

export type ArtistView = {
  name: string
  key: string
  songs: number
  albums: Tile[]
  appearsOn: Tile[]
  looseTracks: SongRow[]
}

export type AlbumView = {
  key: string
  title: string
  albumArtist: string
  isCompilation: boolean
  year: number | null
  durationMs: number
  cover: string | null
  songs: SongRow[]
}

export type TaggedView = { name: string; key: string; songs: number; artists: Tile[] }

/** Another version of a Song (#129): a Song of a Recording version-linked to its own. */
export type VersionRow = {
  song: SongRow
  /** Its version label ("Extended Mix"), or null. */
  label: string | null
  album: { title: string; albumArtist: string } | null
  /** Linked to this Song's Recording directly, so it can be unlinked here. */
  linked: boolean
}

export type SongView = { details: SongDetails; appearsOn: Tile[]; copies: SongRow[]; versions: VersionRow[] }

/** What a page plays: the Queue is started from it. */
export type PlaySource =
  | { kind: 'album'; key: string }
  | { kind: 'artist'; key: string }
  | { kind: 'genre'; key: string }
  | { kind: 'style'; key: string }

export const home = () => invoke<Home>('browse_home')
export const gridCount = (grid: Grid) => invoke<number>('browse_count', { grid })
export const gridPage = (grid: Grid, offset: number, limit: number) =>
  invoke<Tile[]>('browse_page', { grid, offset, limit })
export const artistView = (name: string) => invoke<ArtistView | null>('artist_view', { name })
export const albumView = (artist: string, title: string) => invoke<AlbumView | null>('album_view', { artist, title })
export const taggedView = (kind: Tagged, name: string) => invoke<TaggedView | null>('tagged_view', { kind, name })
export const taggedSongs = (kind: Tagged, key: string, offset: number, limit: number) =>
  invoke<SongRow[]>('tagged_songs', { kind, key, offset, limit })
export const songView = (id: string) => invoke<SongView | null>('song_view', { id })
/** Play from `start` in the order the page shows, or shuffle play. */
export const play = (source: PlaySource, start: number, shuffle: boolean) =>
  invoke<QueueView>('browse_play', { source, start, shuffle })
/** Add to Queue: appends the page's Songs, in the order shown; resolves with how many. */
export const addToQueue = (source: PlaySource) => invoke<number>('browse_add_to_queue', { source })
/** Play next: puts its Songs right after the current one; resolves with how many. */
export const playNext = (source: PlaySource) => invoke<number>('browse_play_next', { source })
/** What a named Album, Artist, Genre or Style plays, or null if no Song is on it any more. */
export const resolve = (entity: Entity) => invoke<PlaySource | null>('browse_resolve', { entity })
/** The ids of its Songs, in the order its page shows them. */
export const songIds = (source: PlaySource) => invoke<string[]>('browse_song_ids', { source })

/** The first few names, the most used first, and how many more there are. */
export type Names = { names: string[]; more: number }

/** What Info shows about an Album, Artist, Genre or Style. Times are Unix milliseconds. */
export type EntityInfo = {
  songs: number
  durationMs: number
  firstYear: number | null
  lastYear: number | null
  genres: Names
  styles: Names
  plays: number
  lastPlayedAt: number | null
  firstAddedAt: number
  lastAddedAt: number
  formats: { name: string; songs: number }[]
  /** Albums only: root-relative, `''` for the Root Folder. Several when they share none. */
  folders: string[]
}
export const info = (source: PlaySource) => invoke<EntityInfo | null>('browse_info', { source })
