// The Files tab's tree (ADR 0001: only the rows in view are drawn). The root folder
// row starts collapsed; a folder row shows its name and song count, and expanding it
// shows its subfolders, then the songs directly in it, indented, with the song
// columns. Song rows work as in every song list: click selects (Cmd/Ctrl-click and
// Shift-click add to it), double-click or Enter plays (the songs of that folder, from
// this one), the row menu acts on the selection, and songs can be dragged onto a
// playlist. A folder row toggles on a single click.
//
// Keyboard (a treegrid): Up/Down move, Home/End go to the ends; Right expands a
// folder or goes to its first row; Left collapses a folder or goes to the folder
// above; Enter plays a song, Space selects it, and either toggles a folder; the menu
// key or Shift+F10 opens a song's menu.
import { useEffect, useRef, useState } from 'react'
import type { DragEvent, KeyboardEvent, MouseEvent } from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import type { SongRow } from '../api'
import { folderSegment, parentFolder, useFileTree } from '../folder'
import type { TreeRow } from '../folder'
import { formatDuration } from '../format'
import type { At } from '../menus/items'
import type { SongMenuAt } from '../menus/rows'
import { menuPointOf } from '../menus/webviewMenu'
import { SONGS, write } from '../playlists/dnd'
import { Link } from '../router'
import { useScrollRestore } from '../scroll'
import { Icon } from '../shell/Icon'
import { CloudBadge, ROW_HEIGHT } from './SongTable'
import './files.css'

/** How far each level is indented, in pixels. */
const INDENT = 18

const STATUS_LABEL: Record<SongRow['status'], string> = {
  present: '',
  missing: 'missing',
  unresolved: 'unresolved',
  unimportable: 'unimportable',
}

function fileName(relPath: string): string {
  return relPath.slice(relPath.lastIndexOf('/') + 1)
}

function songCount(n: number): string {
  return n === 1 ? '1 song' : `${n.toLocaleString()} songs`
}

/** What to show once its row is in the tree: a folder, or a song (by its folder and position there). */
export type RevealTarget = { folder: string } | { folder: string; index: number; song: string }

type Props = {
  libraryId: string
  /** The song playing now. */
  currentId: string | null
  /** Plays the songs directly in `folder`, from `index`. */
  onPlay: (folder: string, index: number, song: SongRow) => void
  /** Opens the song menu for the row or the selection. */
  onRowMenu: (menu: SongMenuAt) => void
  /** A folder or song to expand to, scroll to and highlight. */
  reveal?: RevealTarget | null
}

export function FileTree({ libraryId, currentId, onPlay, onRowMenu, reveal }: Props) {
  const tree = useFileTree(libraryId)
  const { count, rowAt, need, segments, setExpanded, expandTo, indexOfSong } = tree
  const scrollRef = useRef<HTMLDivElement>(null)
  const [selected, setSelected] = useState<string[]>([])
  const anchor = useRef<string | null>(null)
  // The app doesn't use the React Compiler, so this hint about it doesn't apply.
  // oxlint-disable-next-line react/incompatible-library
  const virtualizer = useVirtualizer({
    count,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 10,
  })
  // Back and Forward come back to the same rows, once the expanded folders are listed.
  const restoring = useScrollRestore('files', tree.settled, { element: scrollRef, virtualizer })
  const items = virtualizer.getVirtualItems()
  const first = items[0]?.index ?? 0
  const last = items[items.length - 1]?.index ?? 0

  useEffect(() => {
    if (count > 0) need(first, last)
  }, [need, first, last, count])

  function focusRow(index: number) {
    virtualizer.scrollToIndex(index)
    requestAnimationFrame(() => {
      scrollRef.current?.querySelector<HTMLElement>(`[data-index="${index}"]`)?.focus()
    })
  }

  // Show `reveal`: expand the folders down to it, then, once its row is laid out,
  // scroll to it, focus it and (a song) select it. Once per target.
  const revealed = useRef<RevealTarget | null>(null)
  useEffect(() => {
    if (reveal && revealed.current !== reveal) expandTo(reveal.folder)
  }, [reveal, expandTo])
  useEffect(() => {
    if (!reveal || revealed.current === reveal) return
    const folder = folderSegment(segments, reveal.folder)
    if (!folder?.expanded) return
    let index = folder.start
    if ('song' in reveal) {
      const files = segments.find((s) => s.kind === 'files' && s.folder === reveal.folder)
      if (files?.kind !== 'files' || reveal.index >= files.count) return
      index = files.start + reveal.index
      setSelected([reveal.song])
      anchor.current = reveal.song
    }
    revealed.current = reveal
    if (!restoring) virtualizer.scrollToIndex(index, { align: 'center' })
    requestAnimationFrame(() => {
      scrollRef.current?.querySelector<HTMLElement>(`[data-index="${index}"]`)?.focus({ preventScroll: true })
    })
  }, [reveal, segments, virtualizer, restoring])

  /** The songs an action on `id` applies to: the selection in view if it includes it, in order. */
  function songsFor(id: string): string[] {
    if (!selected.includes(id)) return [id]
    return selected
      .map((s) => [s, indexOfSong(s)] as const)
      .filter(([, i]) => i >= 0)
      .sort((a, b) => a[1] - b[1])
      .map(([s]) => s)
  }

  function onSongClick(e: MouseEvent<HTMLDivElement>, index: number, song: SongRow) {
    if (e.metaKey || e.ctrlKey) {
      setSelected((s) => (s.includes(song.id) ? s.filter((i) => i !== song.id) : [...s, song.id]))
      anchor.current = song.id
      return
    }
    if (e.shiftKey) {
      // From the anchor (if it is still in view) to here, folder rows left out.
      const from = anchor.current === null ? -1 : indexOfSong(anchor.current)
      const ids: string[] = []
      for (let i = Math.min(from < 0 ? index : from, index); i <= Math.max(from, index); i++) {
        const r = rowAt(i)
        if (r?.kind === 'song' && r.song) ids.push(r.song.id)
      }
      setSelected(ids)
      if (from < 0) anchor.current = song.id
      return
    }
    setSelected([song.id])
    anchor.current = song.id
  }

  function openMenu(row: { folder: string; index: number }, song: SongRow, at: At) {
    if (!selected.includes(song.id)) {
      setSelected([song.id])
      anchor.current = song.id
    }
    const songs = songsFor(song.id)
    if (songs.length > 1) onRowMenu({ songs, at })
    else onRowMenu({ songs: [song.id], at, row: song, onPlay: () => onPlay(row.folder, row.index, song) })
  }

  function onDragStart(e: DragEvent<HTMLDivElement>, song: SongRow) {
    write(e.dataTransfer, SONGS, songsFor(song.id))
    e.dataTransfer.effectAllowed = 'copy'
  }

  /** The row of the folder holding `row`, or -1 for the root folder. */
  function parentRow(row: TreeRow): number {
    if (row.kind === 'folder' && row.path === '') return -1
    const parent = row.kind === 'song' ? row.folder : parentFolder(row.path)
    return folderSegment(segments, parent)?.start ?? -1
  }

  function onRowKey(e: KeyboardEvent<HTMLDivElement>, index: number) {
    if (e.target !== e.currentTarget) return
    const row = rowAt(index)
    if (!row) return
    const go = (next: number) => {
      if (next < 0 || next >= count) return
      e.preventDefault()
      focusRow(next)
    }
    switch (e.key) {
      case 'ArrowDown':
        return go(index + 1)
      case 'ArrowUp':
        return go(index - 1)
      case 'Home':
        return go(0)
      case 'End':
        return go(count - 1)
      case 'ArrowRight':
        if (row.kind !== 'folder') return
        e.preventDefault()
        if (!row.expanded) setExpanded(row.path, true)
        else if ((rowAt(index + 1)?.depth ?? 0) > row.depth) go(index + 1)
        return
      case 'ArrowLeft':
        e.preventDefault()
        if (row.kind === 'folder' && row.expanded) setExpanded(row.path, false)
        else go(parentRow(row))
        return
      case 'Enter':
      case ' ':
        e.preventDefault()
        if (row.kind === 'folder') setExpanded(row.path, !row.expanded)
        else if (row.song && e.key === 'Enter') onPlay(row.folder, row.index, row.song)
        else if (row.song) {
          setSelected([row.song.id])
          anchor.current = row.song.id
        }
        return
      case 'ContextMenu':
      case 'F10':
        if (row.kind !== 'song' || !row.song || (e.key === 'F10' && !e.shiftKey)) return
        e.preventDefault()
        openMenu(row, row.song, menuPointOf(e.currentTarget))
        return
    }
  }

  if (tree.total === null || tree.total === 0) {
    return tree.error ? (
      <p role="alert" className="error">
        {tree.error}
      </p>
    ) : (
      <p className="empty muted">{tree.total === null ? 'Loading…' : 'No audio files in the root folder yet.'}</p>
    )
  }

  return (
    <div className="song-table file-tree" role="treegrid" aria-label="Files" aria-rowcount={count + 1}>
      <div role="rowgroup" className="song-table-head">
        <div role="row" aria-rowindex={1} className="song-row">
          {['Title', 'Artist', 'Album', 'Time', 'File'].map((name) => (
            <span key={name} role="columnheader" className={name === 'Time' ? 'num' : undefined}>
              {name}
            </span>
          ))}
        </div>
      </div>
      <div ref={scrollRef} role="rowgroup" className="song-table-body scroll">
        <div style={{ height: virtualizer.getTotalSize(), position: 'relative' }}>
          {items.map((item) => {
            const row = rowAt(item.index)
            const style = { height: ROW_HEIGHT, transform: `translateY(${item.start}px)` }
            const indent = { paddingInlineStart: (row?.depth ?? 0) * INDENT }
            const common = {
              role: 'row',
              'aria-rowindex': item.index + 2,
              'aria-level': (row?.depth ?? 0) + 1,
              'data-index': item.index,
              tabIndex: 0,
              style,
              onKeyDown: (e: KeyboardEvent<HTMLDivElement>) => onRowKey(e, item.index),
            } as const
            if (row?.kind === 'folder') {
              return (
                <div
                  key={item.key}
                  {...common}
                  aria-expanded={row.expanded}
                  aria-busy={row.loading || undefined}
                  className="song-row folder-row"
                  // The second click of a double-click doesn't toggle the folder back.
                  onClick={(e) => {
                    if (e.detail < 2) setExpanded(row.path, !row.expanded)
                  }}
                >
                  <span role="gridcell" className="ell folder-name" style={indent}>
                    <span className="twisty" aria-hidden="true">
                      <Icon name="expand" size={14} />
                    </span>
                    <Icon name="folder" size={16} />
                    <span className="ell">{row.name}</span>{' '}
                    <span className="muted small">{songCount(row.songs)}</span>
                  </span>
                </div>
              )
            }
            const song = row?.song
            if (!row || !song) {
              return (
                <div key={item.key} {...common} className="song-row">
                  <span role="gridcell" className="muted" style={indent}>
                    <span className="twisty" aria-hidden="true" />…
                  </span>
                </div>
              )
            }
            const status = STATUS_LABEL[song.status]
            return (
              <div
                key={item.key}
                {...common}
                aria-current={song.id === currentId ? 'true' : undefined}
                aria-selected={selected.includes(song.id)}
                data-status={song.status}
                className="song-row"
                draggable
                onClick={(e) => onSongClick(e, item.index, song)}
                onDoubleClick={(e) => {
                  if (!e.metaKey && !e.ctrlKey && !e.shiftKey) onPlay(row.folder, row.index, song)
                }}
                onContextMenu={(e) => {
                  e.preventDefault()
                  openMenu(row, song, { x: e.clientX, y: e.clientY })
                }}
                onDragStart={(e) => onDragStart(e, song)}
                title={song.relPath}
              >
                <span role="gridcell" className="ell" style={indent}>
                  <span className="twisty" aria-hidden="true" />
                  {song.title ?? fileName(song.relPath)}
                  {song.cloudOnly && <CloudBadge />}
                  {status && <span className="muted"> ({status})</span>}
                </span>
                <span role="gridcell" className="ell">
                  {song.artist && (
                    <Link to={{ view: 'artist', name: song.artist }} menu={false}>
                      {song.artist}
                    </Link>
                  )}
                </span>
                <span role="gridcell" className="ell">
                  {song.album}
                </span>
                <span role="gridcell" className="num muted">
                  {formatDuration(song.durationMs)}
                </span>
                <span role="gridcell" className="ell muted">
                  {fileName(song.relPath)}
                </span>
              </div>
            )
          })}
        </div>
      </div>
    </div>
  )
}
