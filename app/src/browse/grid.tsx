// The responsive tile grid every grid view uses (Artists, Albums, Genres, Styles):
// as many columns as fit, tiles grown so each row fills the width, and only the rows
// in view drawn, so a 100k-Song Library scrolls smoothly.
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { ReactNode, RefObject } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import { useScrollRestore } from '../scroll'
import { GAP, gridLayout } from './layout'

/** The element's inner width, followed as it changes. */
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

/**
 * `count` items as tiles, `item(i)` drawing each. `onRange(first, last)` tells which
 * items are in view (and near it), so they can be read.
 */
export function VirtualGrid({
  label,
  count,
  item,
  onRange,
}: {
  label: string
  count: number
  item: (index: number) => ReactNode
  onRange?: (first: number, last: number) => void
}) {
  const scrollRef = useRef<HTMLDivElement>(null)
  const width = useWidth(scrollRef)
  const { columns, rowHeight } = gridLayout(width)
  const rows = Math.ceil(count / columns)
  // The app doesn't use the React Compiler, so this hint about it doesn't apply.
  // oxlint-disable-next-line react/incompatible-library
  const virtualizer = useVirtualizer({
    count: rows,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowHeight,
    overscan: 3,
  })
  // Tiles grow and shrink with the width, and so do rows: forget the old heights
  // (before a position is restored, which needs the new ones).
  useLayoutEffect(() => {
    virtualizer.measure()
  }, [virtualizer, rowHeight])
  // Back and Forward come back to the same rows, once the width (so the columns) is known.
  useScrollRestore(`grid:${label}`, count > 0 && width > 0, { element: scrollRef, virtualizer })

  const items = virtualizer.getVirtualItems()
  const first = (items[0]?.index ?? 0) * columns
  const last = Math.min(count - 1, ((items[items.length - 1]?.index ?? 0) + 1) * columns - 1)
  useEffect(() => {
    if (count > 0) onRange?.(first, last)
  }, [onRange, first, last, count])

  return (
    <div ref={scrollRef} className="tile-grid scroll" role="list" aria-label={label}>
      <div style={{ height: virtualizer.getTotalSize(), position: 'relative' }}>
        {items.map((row) => (
          <div
            key={row.key}
            className="tile-grid-row"
            style={{
              transform: `translateY(${row.start}px)`,
              gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
              columnGap: GAP,
            }}
          >
            {Array.from({ length: columns }, (_, c) => {
              const index = row.index * columns + c
              if (index >= count) return null
              return (
                <div role="listitem" key={index}>
                  {item(index)}
                </div>
              )
            })}
          </div>
        ))}
      </div>
    </div>
  )
}
