// Typed wrappers over online lookup's commands in app/src-tauri/src/lookup.rs
// (docs/spec/metadata-lookup.md). The Crate's suggestions UI (#109) builds on these.
import { invoke } from '@tauri-apps/api/core'
import type { SongRow } from '../api'
import type { FieldChange } from '../tags/api'

/** Lookup's settings on this device. The Discogs token itself is never sent back. */
export type LookupSettings = { enabled: boolean; hasDiscogsToken: boolean }

export type LookupActivity = 'off' | 'idle' | 'working' | 'waiting'

export type LookupStatus = {
  activity: LookupActivity
  /** Songs queued by Look up…, not yet looked up. */
  queued: number
  /** Discogs refused the token. */
  discogsRefused: boolean
  /** How far through the open Library lookup is. */
  progress: { checked: number; due: number } | null
}

export type SuggestionField =
  | 'TITLE'
  | 'ARTIST'
  | 'ALBUM'
  | 'ALBUMARTIST'
  | 'DATE'
  | 'TRACKNUMBER'
  | 'DISCNUMBER'
  | 'GENRE'
  | 'STYLE'
  | 'COVER'

export type Suggestion = {
  id: number
  song: string
  field: SuggestionField
  current: string[]
  /** For COVER, the image's SHA-256: fetch it with `suggestionCover`. */
  suggested: string[]
  source: 'musicBrainz' | 'coverArtArchive' | 'discogs'
  releaseId: string
  releaseTitle: string
  /** 0 to 1. */
  confidence: number
  mediaType: string | null
  foundAt: number
}

export type SuggestionPage = { total: number; offset: number; items: Suggestion[]; songs: SongRow[] }

/** What to pass the tag editor's save (`tags_save`) to accept suggestions for one Song. */
export type AcceptedEdit = {
  request: { songs: string[]; changes: FieldChange[] }
  cover: { op: 'pasted'; data: string } | null
}

export const lookupSettings = () => invoke<LookupSettings>('lookup_settings')
export const setLookupEnabled = (on: boolean) => invoke<LookupSettings>('lookup_set_enabled', { on })
/** Sets the Discogs token; null or blank removes it. */
export const setDiscogsToken = (token: string | null) => invoke<LookupSettings>('lookup_set_discogs_token', { token })
export const lookupStatus = () => invoke<LookupStatus>('lookup_status')
/** Look up…: these Songs (and their Albums) first. Nothing is queued while lookup is off. */
export const lookUpSongs = (songs: string[]) =>
  invoke<{ queued: number; enabled: boolean }>('lookup_songs', { songs })
export const suggestions = (offset: number, limit: number) =>
  invoke<SuggestionPage>('lookup_suggestions', { offset, limit })
export const acceptSuggestions = (ids: number[]) => invoke<AcceptedEdit[]>('lookup_accept', { ids })
export const dismissSuggestions = (ids: number[]) => invoke<number>('lookup_dismiss', { ids })
export const suggestionCover = (id: number) => invoke<ArrayBuffer>('lookup_suggestion_cover', { id })
