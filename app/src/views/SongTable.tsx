// A list of Songs that renders only the rows in view, so it stays smooth at
// 100k Songs (ADR 0001). Rows have a fixed height; virtualization is done by
// TanStack Virtual, and rows are fetched a page at a time as they come into view
// (`need`). Table semantics (role="table" with aria-rowcount and aria-rowindex)
// tell assistive tech how big the whole list is.
//
// One rule for every Song row (#136): a click selects it (Cmd/Ctrl-click toggles,
// Shift-click selects a range), and a double-click or Enter plays from it. Rows can
// be dragged (as Songs, e.g. onto a
// Playlist, and within the list if `reorder` is given), and have a menu (right-click,
// the menu key or Shift+F10).
import { useEffect, useRef, useState } from 'react'
import type { DragEvent, KeyboardEvent, MouseEvent } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import type { SongRow } from '../api'
import { parentFolder } from '../folder'
import { formatDuration } from '../format'
import { isMenuKey, menuPointOf } from '../menus/webviewMenu'
import type { Sort, SortColumn } from '../playlists/api'
import { ROWS, SONGS, carries, read, write } from '../playlists/dnd'
import type { RowsPayload } from '../playlists/dnd'
import { Link } from '../router'
import { useScrollRestore } from '../scroll'
import { Icon } from '../shell/Icon'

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
  /** Opens a menu for these rows (the selection, or the row alone) at a point. */
  onRowMenu?: (indexes: number[], at: { x: number; y: number }) => void
  /** Delete or Backspace on these rows. */
  onDeleteRows?: (indexes: number[]) => void
  /** Rows can be dragged within the list: `onDrop` gets the rows and where they go (before that index). */
  reorder?: { list: string; onDrop: (before: number, indexes: number[]) => void }
  /** Column headers sort the view. */
  sort?: Sort | null
  onSort?: (column: SortColumn) => void
  /** A Song to highlight (select) and scroll into view once its row is loaded, e.g. one opened from search. */
  reveal?: string
}

const COLUMNS: [SortColumn, string][] = [
  ['title', 'Title'],
  ['artist', 'Artist'],
  ['album', 'Album'],
  ['time', 'Time'],
  ['file', 'File'],
]

const STATUS_LABEL: Record<SongRow['status'], string> = {
  present: '',
  missing: 'missing',
  unresolved: 'unresolved',
  unimportable: 'unimportable',
}

/** Marks a cloud-only Song (docs/spec/scanning.md, "Cloud-only Songs"). */
export function CloudBadge() {
  return (
    <span className="badge" title="Stored only in the cloud until it is played or downloaded">
      Cloud-only
    </span>
  )
}

function fileName(relPath: string): string {
  return relPath.slice(relPath.lastIndexOf('/') + 1)
}

/** The path inside `folder`. */
function inside(relPath: string, folder: string | undefined): string {
  return folder && relPath.startsWith(`${folder}/`) ? relPath.slice(folder.length + 1) : relPath
}

export function SongTable({
  count,
  rowAt,
  need,
  label,
  currentId,
  onPlay,
  folder,
  onRowMenu,
  onDeleteRows,
  reorder,
  sort,
  onSort,
  reveal,
}: Props) {
  const scrollRef = useRef<HTMLDivElement>(null)
  const [selected, setSelected] = useState<number[]>([])
  const anchor = useRef<number | null>(null)
  const [dropAt, setDropAt] = useState<number | null>(null)
  // A list that grew or shrank starts again with nothing selected.
  const [selectedIn, setSelectedIn] = useState(count)
  if (selectedIn !== count) {
    setSelectedIn(count)
    setSelected([])
  }
  // The app doesn't use the React Compiler, so this hint about it doesn't apply.
  // oxlint-disable-next-line react/incompatible-library
  const virtualizer = useVirtualizer({
    count,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 10,
  })
  // Back and Forward come back to the same rows (a list on a page has one table per label).
  const restoring = useScrollRestore(`songs:${label}`, count > 0, { element: scrollRef, virtualizer })
  const items = virtualizer.getVirtualItems()
  const first = items[0]?.index ?? 0
  const last = items[items.length - 1]?.index ?? 0

  useEffect(() => {
    if (count > 0) need?.(first, last)
  }, [need, first, last, count])

  // Highlight `reveal` once, when its row is there: selected, scrolled to and focused.
  const revealed = useRef<string | null>(null)
  useEffect(() => {
    if (!reveal || revealed.current === reveal) return
    let index = -1
    for (let i = 0; i < count; i++) {
      if (rowAt(i)?.id === reveal) {
        index = i
        break
      }
    }
    if (index < 0) return
    revealed.current = reveal
    setSelected([index])
    anchor.current = index
    // Coming back by Back or Forward keeps where the list was scrolled instead.
    if (!restoring) virtualizer.scrollToIndex(index, { align: 'center' })
    requestAnimationFrame(() => {
      scrollRef.current?.querySelector<HTMLElement>(`[data-index="${index}"]`)?.focus({ preventScroll: true })
    })
  }, [reveal, count, rowAt, virtualizer, restoring])

  function play(index: number) {
    const song = rowAt(index)
    if (song) onPlay(index, song)
  }

  /** The rows an action on `index` applies to: the selection if it includes it. */
  function rowsFor(index: number): number[] {
    return selected.includes(index) ? [...selected].sort((a, b) => a - b) : [index]
  }

  function onRowClick(e: MouseEvent<HTMLDivElement>, index: number) {
    if (e.metaKey || e.ctrlKey) {
      setSelected((s) => (s.includes(index) ? s.filter((i) => i !== index) : [...s, index]))
      anchor.current = index
      return
    }
    if (e.shiftKey && anchor.current !== null) {
      const [from, to] = [Math.min(anchor.current, index), Math.max(anchor.current, index)]
      setSelected(Array.from({ length: to - from + 1 }, (_, i) => from + i))
      return
    }
    setSelected([index])
    anchor.current = index
  }

  function onRowDoubleClick(e: MouseEvent<HTMLDivElement>, index: number) {
    if (e.metaKey || e.ctrlKey || e.shiftKey) return
    play(index)
  }

  function openMenu(index: number, at: { x: number; y: number }) {
    if (!onRowMenu) return
    if (!selected.includes(index)) {
      setSelected([index])
      anchor.current = index
    }
    onRowMenu(rowsFor(index), at)
  }

  function onDragStart(e: DragEvent<HTMLDivElement>, index: number) {
    const indexes = rowsFor(index)
    const ids = indexes.flatMap((i) => rowAt(i)?.id ?? [])
    write(e.dataTransfer, SONGS, ids)
    if (reorder) write(e.dataTransfer, ROWS, { list: reorder.list, indexes } satisfies RowsPayload)
    e.dataTransfer.effectAllowed = 'copyMove'
  }

  function onDragOver(e: DragEvent<HTMLElement>, before: number) {
    if (!reorder || !carries(e.dataTransfer, ROWS)) return
    e.preventDefault()
    e.stopPropagation()
    e.dataTransfer.dropEffect = 'move'
    setDropAt(before)
  }

  function onDrop(e: DragEvent<HTMLElement>, before: number) {
    setDropAt(null)
    const payload = read<RowsPayload>(e.dataTransfer, ROWS)
    if (!reorder || !payload || payload.list !== reorder.list) return
    e.preventDefault()
    e.stopPropagation()
    reorder.onDrop(before, payload.indexes)
  }

  // Up/Down move between rows, scrolling the next one into view first.
  function onRowKey(e: KeyboardEvent<HTMLDivElement>, index: number) {
    if (e.target !== e.currentTarget) return
    if (e.key === 'Enter') {
      e.preventDefault()
      play(index)
      return
    }
    if (e.key === ' ') {
      e.preventDefault()
      setSelected([index])
      anchor.current = index
      return
    }
    if ((e.key === 'Delete' || e.key === 'Backspace') && onDeleteRows) {
      e.preventDefault()
      onDeleteRows(rowsFor(index))
      return
    }
    if (isMenuKey(e)) {
      e.preventDefault()
      openMenu(index, menuPointOf(e.currentTarget))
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
          {COLUMNS.map(([column, name]) => {
            const active = sort?.column === column
            return (
              <span
                key={column}
                role="columnheader"
                className={column === 'time' ? 'num' : undefined}
                aria-sort={active ? (sort.descending ? 'descending' : 'ascending') : undefined}
              >
                {onSort ? (
                  <button type="button" className="sort-button" onClick={() => onSort(column)}>
                    {name}
                    {active && (
                      <span className="sort-arrow" aria-hidden="true">
                        <Icon name={sort.descending ? 'sortDown' : 'sortUp'} size={11} />
                      </span>
                    )}
                  </button>
                ) : (
                  name
                )}
              </span>
            )
          })}
        </div>
      </div>
      <div
        ref={scrollRef}
        role="rowgroup"
        className="song-table-body scroll"
        onDragOver={(e) => onDragOver(e, count)}
        onDragLeave={() => setDropAt(null)}
        onDrop={(e) => onDrop(e, count)}
      >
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
                key={item.key}
                role="row"
                aria-rowindex={item.index + 2}
                aria-current={song.id === currentId ? 'true' : undefined}
                aria-selected={selected.includes(item.index) ? 'true' : undefined}
                data-index={item.index}
                data-status={song.status}
                data-drop={dropAt === item.index ? 'before' : undefined}
                tabIndex={0}
                className="song-row"
                style={style}
                draggable
                onClick={(e) => onRowClick(e, item.index)}
                onDoubleClick={(e) => onRowDoubleClick(e, item.index)}
                onKeyDown={(e) => onRowKey(e, item.index)}
                onContextMenu={(e) => {
                  if (!onRowMenu) return
                  e.preventDefault()
                  openMenu(item.index, { x: e.clientX, y: e.clientY })
                }}
                onDragStart={(e) => onDragStart(e, item.index)}
                onDragOver={(e) => onDragOver(e, item.index)}
                onDrop={(e) => onDrop(e, item.index)}
                onDragEnd={() => setDropAt(null)}
                title={song.relPath}
              >
                <span role="cell" className="ell">
                  {song.title ?? fileName(song.relPath)}
                  {song.cloudOnly && <CloudBadge />}
                  {status && <span className="muted"> ({status})</span>}
                </span>
                <span role="cell" className="ell">
                  {song.artist && (
                    <Link to={{ view: 'artist', name: song.artist }} menu={false}>
                      {song.artist}
                    </Link>
                  )}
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
