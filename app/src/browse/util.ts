// Helpers Browse views share that aren't components.
import * as api from '../api'
import { showToast } from '../playlists/store'
import type { Route } from '../routes'
import * as browse from './api'
import type { PlaySource, Tile } from './api'

export type TileKind = 'album' | 'artist' | 'genre' | 'style'

/** Where a tile leads. */
export function tileRoute(kind: TileKind, tile: Tile): Route {
  if (kind === 'album') return { view: 'album', artist: tile.albumArtist ?? '', title: tile.name }
  return { view: kind, name: tile.name }
}

export function songCount(n: number): string {
  return `${n} ${n === 1 ? 'Song' : 'Songs'}`
}

/** Add to Queue on a page: its Songs, in the order shown, go to the end of the Queue. */
export async function queuePage(source: PlaySource, what: string) {
  try {
    const added = await browse.addToQueue(source)
    showToast(added === 0 ? `Nothing to add from ${what}` : `Added ${songCount(added)} to the Queue`)
  } catch (e) {
    showToast(`Couldn't queue ${what}: ${e}`)
  }
}

/**
 * Play next (right after the current Song) or Add to end of Queue for Songs picked
 * in a list, in the order given. The Queue decides what happens to Missing Songs, as
 * it does for any other Song.
 */
export async function queueSongs(songs: string[], where: 'next' | 'end') {
  if (songs.length === 0) return
  try {
    await (where === 'next' ? api.queuePlayNext(songs) : api.queueAdd(songs))
    const n = songCount(songs.length)
    showToast(where === 'next' ? `Playing ${n} next` : `Added ${n} to the Queue`)
  } catch (e) {
    showToast(`Couldn't queue ${songs.length === 1 ? 'that Song' : 'those Songs'}: ${e}`)
  }
}

/** Plays a page's Songs in the order shown from `start`, or shuffled. */
export async function playFrom(source: PlaySource, what: string, start: number, shuffle: boolean) {
  try {
    await browse.play(source, start, shuffle)
  } catch (e) {
    showToast(`Couldn't play ${what}: ${e}`)
  }
}
