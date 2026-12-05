// Helpers Browse views share that aren't components.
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

/** Plays a page's Songs in the order shown from `start`, or shuffled. */
export async function playFrom(source: PlaySource, what: string, start: number, shuffle: boolean) {
  try {
    await browse.play(source, start, shuffle)
  } catch (e) {
    showToast(`Couldn't play ${what}: ${e}`)
  }
}
