// Typed wrappers over the Housekeeping Crate's commands (app/src-tauri/src/housekeeping.rs)
// and its `crate-changed` event. Retry write and Pick the spelling to keep are the tag
// editor's (../tags/api.ts).
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { SongRow } from '../api'

export type Section = 'problems' | 'needs_decision' | 'new' | 'tag_gaps' | 'not_read_yet'

/** In screen order (as the backend's `ItemKind::ALL`). */
export type ItemKind =
  | 'write_failure'
  | 'unimportable'
  | 'missing'
  | 'unresolved_match'
  | 'recording_suggestion'
  | 'version_suggestion'
  | 'playlist_changed'
  | 'unmatched_entry'
  | 'by_hand'
  | 'new'
  | 'tag_gap'
  | 'loose_track'
  | 'spelling_variant'
  | 'suspicious_separator'
  | 'not_read_yet'

export type Show = 'active' | 'dismissed'

export type VariantField = 'artist' | 'album_artist' | 'album' | 'genre' | 'style'
export type Facet = 'artist' | 'album_artist' | 'genre' | 'style'

/** An Album, as its page is addressed. */
export type AlbumRef = { title: string; albumArtist: string }

export type Spelling = { value: string; songs: number }

/** Why a file can't be imported (`tags::UnimportableCause`). */
export type UnimportableCause = 'not_audio' | 'empty' | 'damaged' | 'unsupported' | 'protected'

export type Detail =
  | { type: 'writeFailure'; id: number; song: string; attemptedAt: number; fields: string[]; reason: string }
  | { type: 'song'; song: string }
  /** Both null for a Song found Unimportable before reasons were kept. */
  | { type: 'unimportable'; song: string; cause: UnimportableCause | null; detail: string | null }
  | { type: 'missing'; song: string; lastSeenAt: number; playlists: number; copies: string[] }
  | { type: 'unresolvedMatch'; relPath: string; size: number; mtime: number; candidates: string[] }
  | { type: 'recordingSuggestion'; song: string; other: string; songAlbum: AlbumRef | null; otherAlbum: AlbumRef | null }
  | {
      type: 'versionSuggestion'
      /** The Song whose Title has a version label. */
      version: string
      /** The Song whose Title is that Title without it. */
      original: string
      label: string
      versionAlbum: AlbumRef | null
      originalAlbum: AlbumRef | null
    }
  | { type: 'playlistChanged'; relPath: string; playlist: string; playlistName: string; changedAt: number }
  | { type: 'unmatchedEntry'; relPath: string; playlist: string; playlistName: string; ord: number; entry: string }
  | { type: 'byHand'; song: string; note: string; addedAt: number }
  | { type: 'tagGap'; song: string; fields: string[] }
  | { type: 'spellingVariant'; field: VariantField; spellings: Spelling[] }
  | { type: 'suspiciousSeparator'; song: string; facet: Facet; field: string; value: string; joiners: string[] }

export type Item = { kind: ItemKind; subject: string; dismissed: boolean; detail: Detail }

export type ItemPage = { kind: ItemKind; total: number; offset: number; items: Item[]; songs: SongRow[] }

export type KindCount = { kind: ItemKind; active: number; dismissed: number }
export type SectionCount = { section: Section; active: number; dismissed: number; kinds: KindCount[] }

export type Overview = {
  /** Active items in Problems and Needs a decision only. */
  badge: number
  dismissed: number
  sections: SectionCount[]
  notReadYetBytes: number
}

export type SplitScope = { type: 'library' } | { type: 'song'; song: string }

export type PlaylistReimport = { entries: number; unresolved: { ord: number; entry: string }[] }

export const overview = () => invoke<Overview>('crate_overview')
export const items = (kind: ItemKind, show: Show, offset: number, limit: number) =>
  invoke<ItemPage>('crate_items', { kind, show, offset, limit })
export const dismiss = (kind: ItemKind, subjects: string[]) => invoke<void>('crate_dismiss', { kind, subjects })
export const undismiss = (kind: ItemKind, subjects: string[]) => invoke<void>('crate_undismiss', { kind, subjects })
/** **Mark reviewed** for these Songs, or every New Song when `songs` is null. */
export const markReviewed = (songs: string[] | null) => invoke<number>('crate_mark_reviewed', { songs })
export const relink = (song: string, path: string) => invoke<void>('crate_relink', { song, path })
export const swapIn = (song: string, replacement: string) => invoke<number>('crate_swap_in', { song, replacement })
export const remove = (songs: string[]) => invoke<number>('crate_remove', { songs })
export const pickMatch = (relPath: string, song: string) => invoke<void>('crate_pick_match', { relPath, song })
/** A Recording decision about two Songs, as stored (`recordings::StoredDecision`). */
export type StoredDecision = { song: string; other: string; kind: 'link' | 'unlink'; decidedAt: number }
/** What Accept link, Reject link or Unlink replaced: what **Undo** takes. */
export type LinkUndo = { song: string; other: string; removed: StoredDecision[] }
export const acceptLink = (song: string, other: string) => invoke<LinkUndo>('crate_accept_link', { song, other })
export const rejectLink = (song: string, other: string) => invoke<LinkUndo>('crate_reject_link', { song, other })
/** **Unlink** another copy on a Song page: the two Songs become different Recordings. */
export const unlinkCopy = (song: string, other: string) => invoke<LinkUndo>('recording_unlink', { song, other })
/** **Undo** an Accept link, Reject link or Unlink: the grouping is as it was. */
export const undoLink = (undo: LinkUndo) => invoke<void>('recording_undo', { undo })
/** A version decision about two Songs, as stored (`versions::StoredVersionDecision`). */
export type StoredVersionDecision = { song: string; other: string; kind: 'link' | 'unlink'; decidedAt: number }
/** What a version decision replaced: what **Undo** takes. */
export type VersionUndo = { song: string; other: string; removed: StoredVersionDecision[] }
/** **Accept** a version suggestion, or **Link a version…**: one is a version of the other. */
export const linkVersion = (song: string, other: string) => invoke<VersionUndo>('version_link', { song, other })
/** **Reject** a version suggestion, or **Unlink** a version on a Song page. */
export const unlinkVersion = (song: string, other: string) => invoke<VersionUndo>('version_unlink', { song, other })
export const undoVersion = (undo: VersionUndo) => invoke<void>('version_undo', { undo })
export const reimportPlaylist = (relPath: string) =>
  invoke<PlaylistReimport>('crate_reimport_playlist', { relPath })
export const keepMyPlaylist = (relPath: string) => invoke<void>('crate_keep_my_playlist', { relPath })
export const splitOn = (facet: Facet, joiner: string, scope: SplitScope) =>
  invoke<void>('crate_split_on', { facet, joiner, scope })
export const neverSplit = (facet: Facet, value: string) => invoke<void>('crate_never_split', { facet, value })
export const gapChecklist = () => invoke<string[]>('crate_gap_checklist')
export const setGapChecklist = (fields: string[]) => invoke<void>('crate_set_gap_checklist', { fields })
/** **Find…** for an unmatched playlist entry: `song` goes where the entry stood. */
export const findEntry = (subject: string, song: string) => invoke<number>('crate_find_entry', { subject, song })
export const removeEntry = (subject: string) => invoke<void>('crate_remove_entry', { subject })
/** **Add to Housekeeping Crate…** with an optional note. Returns how many Songs were added. */
export const addByHand = (songs: string[], note: string) => invoke<number>('crate_add_by_hand', { songs, note })
export const setNote = (song: string, note: string) => invoke<void>('crate_set_note', { song, note })
/** **Done** for Songs added by hand. */
export const done = (songs: string[]) => invoke<number>('crate_done', { songs })

/** Calls `handler` on every `crate-changed` until the returned function is called. */
export function onCrateChanged(handler: () => void): () => void {
  let stop: (() => void) | null = null
  let stopped = false
  listen('crate-changed', () => handler()).then(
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
