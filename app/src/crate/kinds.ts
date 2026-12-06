// What the Crate calls its sections and kinds of item (docs/spec/housekeeping-crate.md).
import type { LibraryStatus } from '../api'
import type { Item, ItemKind, Section, VariantField } from './api'

export const SECTION_TITLE: Record<Section, string> = {
  problems: 'Problems',
  needs_decision: 'Needs a decision',
  new: 'New',
  tag_gaps: 'Tag gaps',
  not_read_yet: 'Not read yet',
}

/** The sections open until the user closes them: the ones the badge counts. */
export const OPEN_AT_FIRST: Record<Section, boolean> = {
  problems: true,
  needs_decision: true,
  new: false,
  tag_gaps: false,
  not_read_yet: false,
}

export const KIND_TITLE: Record<ItemKind, string> = {
  write_failure: 'Failed tag writes',
  unimportable: "Files that can't be imported",
  missing: 'Missing Songs',
  unresolved_match: 'Files matching several Songs',
  recording_suggestion: 'Same Recording?',
  version_suggestion: 'Version links',
  playlist_changed: 'Playlist files changed on disk',
  unmatched_entry: 'Playlist entries that matched no Song',
  by_hand: 'Added by you',
  new: 'New Songs',
  tag_gap: 'Empty fields',
  loose_track: 'Loose tracks',
  spelling_variant: 'Spelling variants',
  suspicious_separator: 'Suspicious separators',
  not_read_yet: 'Cloud-only files not read yet',
}

/** Kinds whose items are each one Song, so they can be selected for a bulk fix. */
export const SONG_KINDS: ReadonlySet<ItemKind> = new Set<ItemKind>([
  'write_failure',
  'unimportable',
  'missing',
  'by_hand',
  'new',
  'tag_gap',
  'loose_track',
  'suspicious_separator',
  'not_read_yet',
])

export const VARIANT_FIELD: Record<VariantField, string> = {
  artist: 'Artist',
  album_artist: 'Album Artist',
  album: 'Album',
  genre: 'Genre',
  style: 'Style',
}

/** Checklist fields as people read them; others are shown as they are stored. */
export const FIELD_NAME: Record<string, string> = {
  TITLE: 'Title',
  ARTIST: 'Artist',
  ALBUMARTIST: 'Album Artist',
  ALBUM: 'Album',
  GENRE: 'Genre',
  STYLE: 'Style',
  YEAR: 'Year',
  COVER: 'Cover art',
  COMPOSER: 'Composer',
  TRACKNUMBER: 'Track number',
  DISCNUMBER: 'Disc number',
  BPM: 'BPM',
  INITIALKEY: 'Key',
  LABEL: 'Label',
  COMMENT: 'Comment',
}

export const fieldName = (field: string) => FIELD_NAME[field] ?? field

/** The fields the checklist offers to tick, defaults first. */
export const CHECKLIST_FIELDS = [
  'TITLE',
  'ARTIST',
  'ALBUMARTIST',
  'GENRE',
  'YEAR',
  'COVER',
  'STYLE',
  'COMPOSER',
  'TRACKNUMBER',
  'BPM',
  'INITIALKEY',
  'LABEL',
]

export const plural = (n: number, one: string, many = `${one}s`) =>
  `${n.toLocaleString()} ${n === 1 ? one : many}`

/** A first guess at what an entry names: its file name without folders or extension. */
export function guessQuery(entry: string): string {
  const name = entry.split(/[\\/]/).pop() ?? entry
  return name
    .replace(/\.[a-z0-9]{2,5}$/i, '')
    .replace(/^\d+[\s.\-_]+/, '')
    .replace(/[_]+/g, ' ')
    .trim()
}

/** How long typing must pause before Find… searches. */
export const FIND_DELAY_MS = 150

/** How many items a kind lists at a time. */
export const PAGE_SIZE = 50

/** The Song an item is about, for Song items. */
export function songOf(item: Item): string | null {
  const d = item.detail
  switch (d.type) {
    case 'writeFailure':
    case 'song':
    case 'unimportable':
    case 'missing':
    case 'tagGap':
    case 'byHand':
    case 'suspiciousSeparator':
      return d.song
    default:
      return null
  }
}

/** Why the open Library refuses changes, in a few words, or null. */
export function readOnlyReason(status: LibraryStatus): string | null {
  if (status.state !== 'open' || !status.readOnly) return null
  const ro = status.readOnly
  switch (ro.reason) {
    case 'newerSchema':
      return 'Fixes are off: a newer version of OpenTransorma saved this Library, so it is open read-only.'
    case 'openElsewhere':
      return `Fixes are off: ${ro.deviceName} has this Library open for changes.`
    case 'leaseLost':
      return `Fixes are off: ${ro.deviceName} took over this Library.`
  }
}
