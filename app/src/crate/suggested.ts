// How the Crate's "Suggested tags" group arranges online lookup's suggestions
// (docs/spec/housekeeping-crate.md, docs/spec/metadata-lookup.md): by Album, then Song,
// then field, each with where it came from.
import type { SongRow } from '../api'
import type { Suggestion, SuggestionField, SuggestionPage } from '../lookup/api'

/** Suggestions read at first, and added by each Show more. */
export const PAGE = 200

export const FIELD_LABEL: Record<SuggestionField, string> = {
  TITLE: 'Title',
  ARTIST: 'Artist',
  ALBUM: 'Album',
  ALBUMARTIST: 'Album Artist',
  DATE: 'Year',
  TRACKNUMBER: 'Track no.',
  DISCNUMBER: 'Disc no.',
  GENRE: 'Genre',
  STYLE: 'Style',
  COVER: 'Cover',
}

export const SOURCE_LABEL: Record<Suggestion['source'], string> = {
  musicBrainz: 'MusicBrainz',
  coverArtArchive: 'Cover Art Archive',
  discogs: 'Discogs',
}

/** One Song's suggestions, in the order lookup stored them. */
export type SongSuggestions = { id: string; song: SongRow | undefined; items: Suggestion[] }

/** A release suggestions came from. */
export type Release = { source: Suggestion['source']; id: string; title: string }

export type SuggestionGroup = {
  key: string
  /** The Album's title, or null for a Song on no Album. */
  album: string | null
  songs: SongSuggestions[]
  /** Every release the group's suggestions came from, first seen first. */
  releases: Release[]
  /** The first suggested cover, to show for the whole group. */
  cover: Suggestion | null
}

const fold = (v: string) => v.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase().trim()

/**
 * Groups a page of suggestions: Songs on the same Album next to each other (the page
 * is ordered by path, so an Album's Songs come together) make one group; a Song on no
 * Album is a group of its own. When the page doesn't hold every suggestion, its last
 * Song may be cut short, so it is left for the next, longer read (unless it is the
 * page's only Song): accepting "all" for a Song must mean all of them.
 */
export function groupSuggestions(page: SuggestionPage): SuggestionGroup[] {
  const rows = new Map(page.songs.map((s) => [s.id, s]))
  const songs: SongSuggestions[] = []
  for (const item of page.items) {
    const last = songs.at(-1)
    if (last?.id === item.song) last.items.push(item)
    else songs.push({ id: item.song, song: rows.get(item.song), items: [item] })
  }
  if (page.offset + page.items.length < page.total && songs.length > 1) songs.pop()

  const groups: SuggestionGroup[] = []
  for (const s of songs) {
    const album = s.song?.album?.trim() || null
    const last = groups.at(-1)
    if (album && last?.album && fold(last.album) === fold(album)) last.songs.push(s)
    else groups.push({ key: album ? `album:${s.id}` : `song:${s.id}`, album, songs: [s], releases: [], cover: null })
  }
  for (const g of groups) {
    for (const item of g.songs.flatMap((s) => s.items)) {
      if (!g.releases.some((r) => r.source === item.source && r.id === item.releaseId)) {
        g.releases.push({ source: item.source, id: item.releaseId, title: item.releaseTitle })
      }
      if (item.field === 'COVER' && !g.cover) g.cover = item
    }
  }
  return groups
}

/** How many suggestions a list of groups holds. */
export const suggestionCount = (groups: SuggestionGroup[]) =>
  groups.reduce((n, g) => n + g.songs.reduce((m, s) => m + s.items.length, 0), 0)

/** A value list as one line: "Rock; Pop", or null when empty. */
export const valueText = (values: string[]) => (values.length ? values.join('; ') : null)
