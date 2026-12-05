// A list of Songs that renders only the rows in view, so it stays smooth at
// 100k Songs (ADR 0001). Rows have a fixed height; virtualization is done by
// TanStack Virtual, and rows are fetched a page at a time as they come into view
// (`need`). Table semantics (role="table" with aria-rowcount and aria-rowindex)
// tell assistive tech how big the whole list is.
import { useEffect, useRef } from 'react'
import type { KeyboardEvent } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import type { SongRow } from '../api'
import { parentFolder } from '../folder'
import { formatDuration } from '../format'
import { Link } from '../router'

export const ROW_HEIGHT = 40

type Props = {
  count: number
  rowAt: (index: number) => SongRow | undefined
  /** Called with the range of rows in view, so their pages can be loaded. */
  need?: (start: number, end: number) => void
  label: string
  /** The Song playing now. */
  currentId: string | null
  onPlay: (index: number, song: SongRow) => void
  /** The folder the list belongs to, so the File column shows paths inside it. */
  folder?: string
}

const STATUS_LABEL: Record<SongRow['status'], string> = {
  present: '',
  missing: 'Missing',
  unresolved: 'Unresolved',
  unimportable: 'Unimportable',
}

function fileName(relPath: string): string {
  return relPath.slice(relPath.lastIndexOf('/') + 1)
}

/** The path inside `folder`. */
function inside(relPath: string, folder: string | undefined): string {
  return folder && relPath.startsWith(`${folder}/`) ? relPath.slice(folder.length + 1) : relPath
}

export function SongTable({ count, rowAt, need, label, currentId, onPlay, folder }: Props) {
  const scrollRef = useRef<HTMLDivElement>(null)
  // The app doesn't use the React Compiler, so this hint about it doesn't apply.
  // oxlint-disable-next-line react/incompatible-library
  const virtualizer = useVirtualizer({
    count,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 10,
  })
  const items = virtualizer.getVirtualItems()
  const first = items[0]?.index ?? 0
  const last = items[items.length - 1]?.index ?? 0

  useEffect(() => {
    if (count > 0) need?.(first, last)
  }, [need, first, last, count])

  function play(index: number) {
    const song = rowAt(index)
    if (song) onPlay(index, song)
  }

  // Up/Down move between rows, scrolling the next one into view first.
  function onRowKey(e: KeyboardEvent<HTMLDivElement>, index: number) {
    if (e.target !== e.currentTarget) return
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault()
      play(index)
      return
    }
    const step = e.key === 'ArrowDown' ? 1 : e.key === 'ArrowUp' ? -1 : 0
    const next = index + step
    if (step === 0 || next < 0 || next >= count) return
    e.preventDefault()
    virtualizer.scrollToIndex(next)
    requestAnimationFrame(() => {
      scrollRef.current?.querySelector<HTMLElement>(`[data-index="${next}"]`)?.focus()
    })
  }

  return (
    <div className="song-table" role="table" aria-label={label} aria-rowcount={count + 1}>
      <div role="rowgroup" className="song-table-head">
        <div role="row" aria-rowindex={1} className="song-row">
          <span role="columnheader">Title</span>
          <span role="columnheader">Artist</span>
          <span role="columnheader">Album</span>
          <span role="columnheader" className="num">
            Time
          </span>
          <span role="columnheader">File</span>
        </div>
      </div>
      <div ref={scrollRef} role="rowgroup" className="song-table-body scroll">
        <div style={{ height: virtualizer.getTotalSize(), position: 'relative' }}>
          {items.map((item) => {
            const song = rowAt(item.index)
            const style = { height: ROW_HEIGHT, transform: `translateY(${item.start}px)` }
            if (!song) {
              return (
                <div key={item.key} role="row" aria-rowindex={item.index + 2} className="song-row" style={style}>
                  <span role="cell" className="muted">
                    …
                  </span>
                </div>
              )
            }
            const status = STATUS_LABEL[song.status]
            const dir = parentFolder(song.relPath)
            return (
              <div
                key={song.id}
                role="row"
                aria-rowindex={item.index + 2}
                aria-current={song.id === currentId ? 'true' : undefined}
                data-index={item.index}
                data-status={song.status}
                tabIndex={0}
                className="song-row"
                style={style}
                onClick={() => play(item.index)}
                onKeyDown={(e) => onRowKey(e, item.index)}
                title={song.relPath}
              >
                <span role="cell" className="ell">
                  {song.title ?? fileName(song.relPath)}
                  {song.cloudOnly && <span className="muted"> (cloud-only)</span>}
                  {status && <span className="muted"> ({status})</span>}
                </span>
                <span role="cell" className="ell">
                  {song.artist && <Link to={{ view: 'artist', name: song.artist }}>{song.artist}</Link>}
                </span>
                <span role="cell" className="ell">
                  {song.album}
                </span>
                <span role="cell" className="num muted">
                  {formatDuration(song.durationMs)}
                </span>
                <span role="cell" className="ell muted">
                  {dir && dir !== folder ? (
                    <Link to={{ view: 'files', folder: dir }}>{inside(song.relPath, folder)}</Link>
                  ) : (
                    inside(song.relPath, folder)
                  )}
                </span>
              </div>
            )
          })}
        </div>
      </div>
    </div>
  )
}
