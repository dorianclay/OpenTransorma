// Browse views and entity pages (docs/spec/browse.md).
import type { Route } from '../routes'

export { AlbumPage, ArtistPage, TaggedPage } from './EntityPages'
export { GridPage } from './GridPage'
export { HomePage } from './HomePage'
export { SongPage } from './SongPage'

/** Views whose list fills the page and scrolls by itself (Browse's, and the Playlists tab's grid). */
const FILLS: ReadonlySet<Route['view']> = new Set([
  'artists',
  'albums',
  'genres',
  'styles',
  'album',
  'genre',
  'style',
  'playlists',
])

export function fillsPage(route: Route): boolean {
  return FILLS.has(route.view)
}
