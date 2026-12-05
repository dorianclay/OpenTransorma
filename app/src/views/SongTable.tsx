// A list of Songs that renders only the rows in view, so it stays smooth at
// 100k Songs (ADR 0001). Rows have a fixed height; virtualization is done by
// TanStack Virtual. Table semantics (role="table" with aria-rowcount and
// aria-rowindex) tell assistive tech how big the whole list is.
import { useRef } from 'react'
import type { KeyboardEvent } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import type { SongEntry } from '../api'
import { parentFolder } from '../folder'
import { Link } from '../router'

export const ROW_HEIGHT = 40

type Props = {
  songs: SongEntry[]
  label: string
  currentPath: string | null
  onPlay: (song: SongEntry) => void
  /** The folder the list belongs to, so the Folder column can show paths inside it. */
  folder?: string | null
}

function relativeFolder(path: string, base: string | null | undefined): string {
  const dir = parentFolder(path)
  if (!base) return dir
  const trimmed = base.replace(/[\\/]+$/, '')
  if (dir === trimmed) return ''
  return dir.startsWith(trimmed) ? dir.slice(trimmed.length + 1) : dir
}

export function SongTable({ songs, label, currentPath, onPlay, folder }: Props) {
  const scrollRef = useRef<HTMLDivElement>(null)
  // The app doesn't use the React Compiler, so this hint about it doesn't apply.
  // oxlint-disable-next-line react/incompatible-library
  const virtualizer = useVirtualizer({
    count: songs.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 10,
  })

  // Up/Down move between rows, scrolling the next one into view first.
  function onRowKey(e: KeyboardEvent<HTMLDivElement>, index: number) {
    if (e.target !== e.currentTarget) return
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault()
      onPlay(songs[index])
      return
    }
    const step = e.key === 'ArrowDown' ? 1 : e.key === 'ArrowUp' ? -1 : 0
    const next = index + step
    if (step === 0 || next < 0 || next >= songs.length) return
    e.preventDefault()
    virtualizer.scrollToIndex(next)
    requestAnimationFrame(() => {
      scrollRef.current?.querySelector<HTMLElement>(`[data-index="${next}"]`)?.focus()
    })
  }

  return (
    <div className="song-table" role="table" aria-label={label} aria-rowcount={songs.length + 1}>
      <div role="rowgroup" className="song-table-head">
        <div role="row" aria-rowindex={1} className="song-row">
          <span role="columnheader">Title</span>
          <span role="columnheader">Artist</span>
          <span role="columnheader">Folder</span>
        </div>
      </div>
      <div ref={scrollRef} role="rowgroup" className="song-table-body scroll">
        <div style={{ height: virtualizer.getTotalSize(), position: 'relative' }}>
          {virtualizer.getVirtualItems().map((item) => {
            const song = songs[item.index]
            const dir = relativeFolder(song.path, folder)
            return (
              <div
                key={song.path}
                role="row"
                aria-rowindex={item.index + 2}
                aria-current={song.path === currentPath ? 'true' : undefined}
                data-index={item.index}
                tabIndex={0}
                className="song-row"
                style={{ height: ROW_HEIGHT, transform: `translateY(${item.start}px)` }}
                onClick={() => onPlay(song)}
                onKeyDown={(e) => onRowKey(e, item.index)}
                title={song.path}
              >
                <span role="cell" className="ell">
                  {song.title}
                  {song.cloudOnly && <span className="muted"> (cloud-only)</span>}
                </span>
                <span role="cell" className="ell">
                  {song.artist && <Link to={{ view: 'artist', name: song.artist }}>{song.artist}</Link>}
                </span>
                <span role="cell" className="ell">
                  {dir && <Link to={{ view: 'files', folder: parentFolder(song.path) }}>{dir}</Link>}
                </span>
              </div>
            )
          })}
        </div>
      </div>
    </div>
  )
}
