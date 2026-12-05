// Browse views and entity pages (docs/spec/browse.md).
import type { Route } from '../routes'

export { AlbumPage, ArtistPage, TaggedPage } from './EntityPages'
export { GridPage } from './GridPage'
export { HomePage } from './HomePage'
export { SongPage } from './SongPage'

/** Browse views whose list fills the page and scrolls by itself. */
const FILLS: ReadonlySet<Route['view']> = new Set(['artists', 'albums', 'genres', 'styles', 'album', 'genre', 'style'])

export function fillsPage(route: Route): boolean {
  return FILLS.has(route.view)
}
