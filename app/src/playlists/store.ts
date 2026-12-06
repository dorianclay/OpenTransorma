// What every Playlist control shares: the one toast (with Undo), the one open
// dialog, recently used Playlists, and the actions that use them. Kept outside React
// so a Song list anywhere can add to a Playlist without threading state through the
// shell; <PlaylistOverlays> renders it.
import { useCallback, useEffect, useState, useSyncExternalStore } from 'react'
import type { ReactNode } from 'react'
import * as api from '../api'
import * as playlists from './api'
import type { Deleted, PlaylistNode } from './api'

export type Toast = { id: number; message: string; undo?: () => Promise<void> }
/** A dialog's content; it calls `close` when done. */
export type Dialog = (close: () => void) => ReactNode

type State = { toast: Toast | null; dialog: { id: number; render: Dialog } | null }

let state: State = { toast: null, dialog: null }
let nextId = 1
const subscribers = new Set<() => void>()

function set(change: Partial<State>) {
  state = { ...state, ...change }
  subscribers.forEach((notify) => notify())
}

function subscribe(notify: () => void) {
  subscribers.add(notify)
  return () => subscribers.delete(notify)
}

export function useOverlays(): State {
  return useSyncExternalStore(subscribe, () => state)
}

export function showToast(message: string, undo?: () => Promise<void>) {
  set({ toast: { id: nextId++, message, undo } })
}

export function dismissToast(id: number) {
  if (state.toast?.id === id) set({ toast: null })
}

export function openDialog(render: Dialog) {
  const id = nextId++
  set({ dialog: { id, render } })
  return () => {
    if (state.dialog?.id === id) set({ dialog: null })
  }
}

export function closeDialog() {
  set({ dialog: null })
}

// ---- Recently used Playlists (this device only) ----

const RECENT_KEY = 'opentransorma.playlists.recent'
const RECENT_KEPT = 5

export function recentPlaylists(): string[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(RECENT_KEY) ?? '[]')
    return Array.isArray(value) ? value.filter((v): v is string => typeof v === 'string') : []
  } catch {
    return []
  }
}

export function rememberPlaylist(id: string) {
  const list = [id, ...recentPlaylists().filter((x) => x !== id)].slice(0, RECENT_KEPT)
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(list))
  } catch {
    // Storage can be unavailable; recents then last for this session only.
  }
}

// ---- The tree ----

export type FlatPlaylist = { id: string; name: string; path: string[] }

/** Every Playlist in sidebar order, with the folders it is in. */
export function flatten(nodes: PlaylistNode[], path: string[] = []): FlatPlaylist[] {
  return nodes.flatMap((node) =>
    node.type === 'folder'
      ? flatten(node.children, [...path, node.name])
      : [{ id: node.id, name: node.name, path }],
  )
}

type Folder = Extract<PlaylistNode, { type: 'folder' }>

/** The folders down to `id`, outermost first, or null when it isn't in the tree. */
export function folderPath(nodes: PlaylistNode[], id: string): Folder[] | null {
  for (const node of nodes) {
    if (node.type !== 'folder') continue
    if (node.id === id) return [node]
    const inside = folderPath(node.children, id)
    if (inside) return [node, ...inside]
  }
  return null
}

/** How many Playlists a folder holds, subfolders included, and their Songs. */
export function folderTotals(folder: Folder): { playlists: number; songs: number } {
  let total = { playlists: 0, songs: 0 }
  for (const child of folder.children) {
    if (child.type === 'playlist') total = { playlists: total.playlists + 1, songs: total.songs + child.songs }
    else {
      const inner = folderTotals(child)
      total = { playlists: total.playlists + inner.playlists, songs: total.songs + inner.songs }
    }
  }
  return total
}

/** The Playlist tree, read again whenever it may have changed. */
export function usePlaylistTree() {
  const [nodes, setNodes] = useState<PlaylistNode[]>([])
  const [error, setError] = useState<string | null>(null)
  const reload = useCallback(() => {
    playlists.playlistTree().then(
      (tree) => {
        setNodes(tree ?? [])
        setError(null)
      },
      (e) => {
        setNodes([])
        // No Library open is not an error worth showing here.
        setError(String(e).includes('no library') ? null : String(e))
      },
    )
  }, [])
  useEffect(() => {
    reload()
    const stops = [api.on('playlists-changed', reload), api.on('songs-changed', reload), api.on('library-status', reload)]
    return () => stops.forEach((stop) => stop())
  }, [reload])
  return { nodes, error, reload }
}

/** Whether the open Library is read-only, so changes are refused. */
export function useReadOnly(): boolean {
  const [readOnly, setReadOnly] = useState(false)
  useEffect(() => {
    const update = (s: api.LibraryStatus) => setReadOnly(s.state === 'open' && s.readOnly !== null)
    const stop = api.on('library-status', update)
    api.libraryStatus().then(update, () => {})
    return stop
  }, [])
  return readOnly
}

// ---- Actions ----

const songs = (n: number) => `${n} ${n === 1 ? 'song' : 'songs'}`

/**
 * Adds Songs to a Playlist, asking "Already in *name* · Add anyway / Skip" first if
 * some are there already. `ask` shows that question and resolves with the answer
 * (null to cancel).
 */
export async function addToPlaylist(
  playlist: { id: string; name: string },
  songIds: string[],
  ask: (already: number) => Promise<'addAnyway' | 'skip' | null>,
) {
  if (songIds.length === 0) return
  try {
    let outcome = await playlists.addSongs(playlist.id, songIds, 'ask')
    if (outcome.outcome === 'alreadyThere') {
      const answer = await ask(outcome.songs.length)
      if (!answer) return
      outcome = await playlists.addSongs(playlist.id, songIds, answer)
    }
    rememberPlaylist(playlist.id)
    if (outcome.outcome === 'added') {
      showToast(
        outcome.added === 0 ? `Nothing added to ${playlist.name}` : `Added ${songs(outcome.added)} to ${playlist.name}`,
      )
    }
  } catch (e) {
    showToast(`Couldn't add to ${playlist.name}: ${e}`)
  }
}

/** Shows a deletion's toast with Undo. */
export function deletedToast(what: string, deleted: Deleted) {
  showToast(`Deleted ${what}`, async () => {
    try {
      await playlists.undoDelete(deleted)
    } catch (e) {
      showToast(`Couldn't undo: ${e}`)
    }
  })
}
