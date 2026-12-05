// The Artists, Albums, Genres and Styles tabs: every one of them as tiles, read a
// page at a time and drawn only while in view, so a 100k-Song Library scrolls
// smoothly. Rows of tiles are virtualized like the Song table's rows.
import { useCallback, useEffect, useRef, useState } from 'react'
import type { RefObject } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import * as browse from './api'
import type { Grid, Tile } from './api'
import { usePaged } from './load'
import { TileCard } from './tiles'
import type { TileKind } from './util'

const TILE_WIDTH = 168
const GAP = 20
const ROW_HEIGHT = TILE_WIDTH + 64

const GRIDS: Record<Grid, { title: string; kind: TileKind; none: string }> = {
  artists: { title: 'Artists', kind: 'artist', none: 'No Artists yet.' },
  albums: { title: 'Albums', kind: 'album', none: 'No Albums yet.' },
  genres: { title: 'Genres', kind: 'genre', none: 'No Genres yet.' },
  styles: { title: 'Styles', kind: 'style', none: 'No Styles yet.' },
}

/** How many tiles fit across `width`. */
function columnsFor(width: number): number {
  return Math.max(1, Math.floor((width + GAP) / (TILE_WIDTH + GAP)))
}

/** The scroll area's width, followed as it changes. */
function useWidth(ref: RefObject<HTMLElement | null>): number {
  const [width, setWidth] = useState(0)
  useEffect(() => {
    const el = ref.current
    if (!el) return
    const measure = () => setWidth(el.clientWidth)
    measure()
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    return () => observer.disconnect()
  }, [ref])
  return width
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
  const scrollRef = useRef<HTMLDivElement>(null)
  const columns = columnsFor(useWidth(scrollRef))
  const rows = Math.ceil(tiles.count / columns)
  // The app doesn't use the React Compiler, so this hint about it doesn't apply.
  // oxlint-disable-next-line react/incompatible-library
  const virtualizer = useVirtualizer({
    count: rows,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 3,
  })
  const items = virtualizer.getVirtualItems()
  const first = (items[0]?.index ?? 0) * columns
  const last = Math.min(tiles.count - 1, ((items[items.length - 1]?.index ?? 0) + 1) * columns - 1)
  const { need } = tiles

  useEffect(() => {
    if (tiles.count > 0) need(first, last)
  }, [need, first, last, tiles.count])

  return (
    <div ref={scrollRef} className="tile-grid scroll" role="list" aria-label={label}>
      <div style={{ height: virtualizer.getTotalSize(), position: 'relative' }}>
        {items.map((row) => (
          <div
            key={row.key}
            className="tile-grid-row"
            style={{
              transform: `translateY(${row.start}px)`,
              gridTemplateColumns: `repeat(${columns}, ${TILE_WIDTH}px)`,
            }}
          >
            {Array.from({ length: columns }, (_, c) => {
              const index = row.index * columns + c
              if (index >= tiles.count) return null
              const tile = tiles.rowAt(index)
              return (
                <div role="listitem" key={index}>
                  {tile ? <TileCard kind={kind} tile={tile} /> : <div className="tile tile-loading" aria-busy="true" />}
                </div>
              )
            })}
          </div>
        ))}
      </div>
    </div>
  )
}
