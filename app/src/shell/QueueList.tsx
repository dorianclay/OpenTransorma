// The Queue in the right sidebar (docs/spec/queue-and-playback.md, "The Queue"):
// one flat list, played Songs greyed out above the current one and still
// clickable, reordered by dragging an entry's handle (or with Up/Down on it).
//
// A Queue can hold a whole folder, so the list is virtualized like the Song
// tables, and Songs' names are fetched only for the entries in view.
import { useCallback, useEffect, useRef, useState } from 'react'
import type { KeyboardEvent, PointerEvent } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import * as api from '../api'
import type { QueueEntry, SongRow } from '../api'
import { formatDuration } from '../format'
import type { At } from '../menus/items'
import { SongMenu } from '../menus/SongMenu'
import type { Player } from '../player'
import { Icon } from './Icon'

export const QUEUE_ROW_HEIGHT = 48

/** Songs' rows by id: a row, null once known not to be in the Library, undefined while loading. */
function useQueueSongs() {
  const [rows, setRows] = useState<Map<string, SongRow | null>>(new Map())
  const requested = useRef(new Set<string>())
  // Bumped when Songs change, so the entries in view are read again.
  const [generation, setGeneration] = useState(0)

  useEffect(
    () =>
      api.on('songs-changed', () => {
        requested.current.clear()
        setGeneration((g) => g + 1)
      }),
    [],
  )

  const need = useCallback((ids: string[]) => {
    const missing = [...new Set(ids)].filter((id) => !requested.current.has(id))
    if (missing.length === 0) return
    missing.forEach((id) => requested.current.add(id))
    api.songsById(missing).then(
      (found) => {
        setRows((prev) => {
          const next = new Map(prev)
          for (const id of missing) next.set(id, null)
          for (const row of found ?? []) next.set(row.id, row)
          return next
        })
      },
      () => missing.forEach((id) => requested.current.delete(id)),
    )
  }, [])

  return { rows, need, generation }
}

function fileName(relPath: string): string {
  return relPath.slice(relPath.lastIndexOf('/') + 1)
}

type Drag = { entry: string; from: number; over: number }

export function QueueList({ player }: { player: Player }) {
  const { entries, currentIndex, status } = player.queue
  const { rows, need, generation } = useQueueSongs()
  const scrollRef = useRef<HTMLDivElement>(null)
  const [menu, setMenu] = useState<{ entry: QueueEntry; at: At } | null>(null)
  // The drag in progress: state to draw it, ref for the window listeners.
  const [drag, setDragState] = useState<Drag | null>(null)
  const dragRef = useRef<Drag | null>(null)
  const setDrag = useCallback((d: Drag | null) => {
    dragRef.current = d
    setDragState(d)
  }, [])

  // The app doesn't use the React Compiler, so this hint about it doesn't apply.
  // oxlint-disable-next-line react/incompatible-library
  const virtualizer = useVirtualizer({
    count: entries.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => QUEUE_ROW_HEIGHT,
    overscan: 8,
    getItemKey: (i) => entries[i]?.id ?? i,
  })
  const items = virtualizer.getVirtualItems()
  const first = items[0]?.index ?? 0
  const last = items[items.length - 1]?.index ?? -1

  useEffect(() => {
    need(entries.slice(first, last + 1).map((e) => e.song))
  }, [need, entries, first, last, generation])

  // Bring the current Song into view when it changes, with the played ones above it.
  const currentEntry = currentIndex === null ? null : (entries[currentIndex]?.id ?? null)
  useEffect(() => {
    if (currentIndex !== null) virtualizer.scrollToIndex(currentIndex, { align: 'start' })
    // Only when the current entry changes, not on every edit.
    // oxlint-disable-next-line react/exhaustive-deps
  }, [currentEntry])

  // Dragging: follow the pointer over the rows, move the entry on release.
  const dragging = drag !== null
  const { move } = player
  useEffect(() => {
    if (!dragging) return
    function onMove(e: globalThis.PointerEvent) {
      const row = document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>('[data-queue-index]')
      const d = dragRef.current
      if (!row || !d) return
      const over = Number(row.dataset.queueIndex)
      if (over !== d.over) setDrag({ ...d, over })
    }
    function onUp() {
      const d = dragRef.current
      setDrag(null)
      if (d && d.over !== d.from) move(d.entry, d.over)
    }
    function onKey(e: globalThis.KeyboardEvent) {
      if (e.key === 'Escape') setDrag(null)
    }
    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', onUp)
    window.addEventListener('keydown', onKey)
    return () => {
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', onUp)
      window.removeEventListener('keydown', onKey)
    }
  }, [dragging, move, setDrag])

  function startDrag(e: PointerEvent<HTMLButtonElement>, entry: QueueEntry, index: number) {
    if (e.button !== 0) return
    e.preventDefault()
    setDrag({ entry: entry.id, from: index, over: index })
  }

  function onGripKey(e: KeyboardEvent<HTMLButtonElement>, entry: QueueEntry, index: number) {
    const to = e.key === 'ArrowUp' ? index - 1 : e.key === 'ArrowDown' ? index + 1 : null
    if (to === null || to < 0 || to >= entries.length) return
    e.preventDefault()
    player.move(entry.id, to)
  }

  const playing = status === 'playing' || status === 'downloading'

  return (
    <div ref={scrollRef} className="queue-scroll scroll">
      <ol className="queue-list" aria-label="Queue" style={{ height: virtualizer.getTotalSize() }}>
        {items.map((item) => {
          const index = item.index
          const entry = entries[index]
          if (!entry) return null
          const row = rows.get(entry.song)
          const name = row ? (row.title ?? fileName(row.relPath)) : row === null ? 'Unknown song' : '…'
          const artist = row?.artist ?? entry.artist
          const current = index === currentIndex
          const played = currentIndex !== null && index < currentIndex
          const dragged = drag?.entry === entry.id
          const target = drag && !dragged && drag.over === index ? (drag.over < drag.from ? 'before' : 'after') : null
          const className = ['queue-row', played && 'played', dragged && 'dragging', target && `drop-${target}`]
            .filter(Boolean)
            .join(' ')
          return (
            <li
              key={item.key}
              data-queue-index={index}
              aria-current={current ? 'true' : undefined}
              aria-setsize={entries.length}
              aria-posinset={index + 1}
              className={className}
              onContextMenu={(e) => {
                e.preventDefault()
                setMenu({ entry, at: { x: e.clientX, y: e.clientY } })
              }}
              style={{ height: QUEUE_ROW_HEIGHT, transform: `translateY(${item.start}px)` }}
            >
              <button
                type="button"
                className="queue-grip"
                aria-label={`Move ${name}`}
                title="Drag to reorder (or use the Up and Down keys)"
                onPointerDown={(e) => startDrag(e, entry, index)}
                onKeyDown={(e) => onGripKey(e, entry, index)}
              >
                <Icon name="grip" size={16} />
              </button>
              <button
                type="button"
                className="queue-song"
                title={row?.relPath}
                onClick={() => {
                  if (!(current && playing)) player.jumpTo(entry.id)
                }}
              >
                <span className="ell queue-title">
                  {name}
                  {entry.flag === 'missing' && <span className="muted"> (missing)</span>}
                  {current && status === 'downloading' && <span className="muted"> (Downloading…)</span>}
                </span>
                {artist && <span className="ell small muted">{artist}</span>}
              </button>
              <span className="small muted num">{formatDuration(row?.durationMs ?? null)}</span>
              <button
                type="button"
                className="icon-button queue-remove"
                aria-label={`Remove ${name} from the queue`}
                title="Remove from the queue"
                onClick={() => player.remove(entry.id)}
              >
                <Icon name="close" size={14} />
              </button>
            </li>
          )
        })}
      </ol>
      {/* Play and Remove act on the entry: a Song can be in the Queue more than once. */}
      {menu && (
        <SongMenu
          songs={[menu.entry.song]}
          row={rows.get(menu.entry.song)}
          at={menu.at}
          onPlay={() => void player.jumpTo(menu.entry.id)}
          playDisabled={playing && menu.entry.id === currentEntry}
          remove={{ label: 'Remove from queue', onSelect: () => void player.remove(menu.entry.id) }}
          onClose={() => setMenu(null)}
        />
      )}
    </div>
  )
}
