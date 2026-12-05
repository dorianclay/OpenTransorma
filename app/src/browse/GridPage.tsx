// The Artists, Albums, Genres and Styles tabs: every one of them as tiles, read a
// page at a time and drawn only while in view, so a 100k-Song Library scrolls
// smoothly. The grid itself (columns, tile sizes, virtualized rows) is in grid.tsx.
import { useCallback } from 'react'
import * as browse from './api'
import type { Grid, Tile } from './api'
import { VirtualGrid } from './grid'
import { usePaged } from './load'
import { TileCard } from './tiles'
import type { TileKind } from './util'

const GRIDS: Record<Grid, { title: string; kind: TileKind; none: string }> = {
  artists: { title: 'Artists', kind: 'artist', none: 'No Artists yet.' },
  albums: { title: 'Albums', kind: 'album', none: 'No Albums yet.' },
  genres: { title: 'Genres', kind: 'genre', none: 'No Genres yet.' },
  styles: { title: 'Styles', kind: 'style', none: 'No Styles yet.' },
}

export function GridPage({ grid }: { grid: Grid }) {
  const { title, kind, none } = GRIDS[grid]
  const count = useCallback(() => browse.gridCount(grid), [grid])
  const page = useCallback((offset: number, limit: number) => browse.gridPage(grid, offset, limit), [grid])
  const tiles = usePaged<Tile>(count, page)

  return (
    <section className="page-body files">
      <h1 className="page-title">{title}</h1>
      {tiles.error && (
        <p role="alert" className="error">
          {tiles.error}
        </p>
      )}
      {tiles.count > 0 ? (
        <TileGrid label={title} kind={kind} tiles={tiles} />
      ) : (
        <p className="empty muted">{tiles.loading ? 'Loading…' : none}</p>
      )}
    </section>
  )
}

function TileGrid({
  label,
  kind,
  tiles,
}: {
  label: string
  kind: TileKind
  tiles: { count: number; rowAt: (i: number) => Tile | undefined; need: (start: number, end: number) => void }
}) {
  return (
    <VirtualGrid
      label={label}
      count={tiles.count}
      onRange={tiles.need}
      item={(index) => {
        const tile = tiles.rowAt(index)
        return tile ? <TileCard kind={kind} tile={tile} /> : <div className="tile tile-loading" aria-busy="true" />
      }}
    />
  )
}
