// The Files view's state: a chosen folder and the Songs in it. Kept above the
// views so it survives moving between tabs. Until the Library is wired up this
// is a direct folder listing (the tracer bullet), not the Library's file tree.
import { useCallback, useRef, useState } from 'react'
import { open } from '@tauri-apps/plugin-dialog'
import * as api from './api'
import type { SongEntry } from './api'

export type FolderListing = {
  /** The folder the user chose; breadcrumbs start here. */
  root: string | null
  /** The folder currently listed: the root or a folder inside it. */
  folder: string | null
  songs: SongEntry[]
  scanning: boolean
  error: string | null
  /** Ask for a folder; returns it, or null if the user cancelled. */
  choose: () => Promise<string | null>
  list: (folder: string) => Promise<void>
}

export function useFolderListing(): FolderListing {
  const [root, setRoot] = useState<string | null>(null)
  const [folder, setFolder] = useState<string | null>(null)
  const [songs, setSongs] = useState<SongEntry[]>([])
  const [scanning, setScanning] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const latest = useRef(0)

  const list = useCallback(async (path: string) => {
    const request = ++latest.current
    setFolder(path)
    setError(null)
    setScanning(true)
    try {
      const found = await api.listSongs(path)
      if (request === latest.current) setSongs(found)
    } catch (e) {
      if (request === latest.current) {
        setSongs([])
        setError(String(e))
      }
    } finally {
      if (request === latest.current) setScanning(false)
    }
  }, [])

  const choose = useCallback(async () => {
    const picked = await open({ directory: true, multiple: false })
    if (typeof picked !== 'string') return null
    setRoot(picked)
    await list(picked)
    return picked
  }, [list])

  return { root, folder, songs, scanning, error, choose, list }
}

/** The folders from root down to folder, each with its name and full path. */
export function breadcrumbs(root: string, folder: string): { name: string; path: string }[] {
  const sep = root.includes('\\') && !root.includes('/') ? '\\' : '/'
  const trimmedRoot = root.replace(/[\\/]+$/, '')
  const rootName = trimmedRoot.split(/[\\/]/).pop() || trimmedRoot || sep
  const crumbs = [{ name: rootName, path: root }]
  const rest = folder.slice(trimmedRoot.length)
  if (!folder.startsWith(trimmedRoot) || !/^[\\/]/.test(rest)) return crumbs
  let path = trimmedRoot
  for (const part of rest.split(/[\\/]/).filter(Boolean)) {
    path = `${path}${sep}${part}`
    crumbs.push({ name: part, path })
  }
  return crumbs
}

/** The folder holding a file. */
export function parentFolder(path: string): string {
  const cut = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'))
  return cut > 0 ? path.slice(0, cut) : path
}

/** The folders directly inside folder that hold Songs, by name. */
export function subfolders(folder: string, songs: SongEntry[]): { name: string; path: string }[] {
  const base = folder.replace(/[\\/]+$/, '')
  const found = new Map<string, string>()
  for (const song of songs) {
    if (!song.path.startsWith(base)) continue
    const parts = song.path.slice(base.length).split(/[\\/]/).filter(Boolean)
    if (parts.length < 2 || found.has(parts[0])) continue
    const sep = song.path[base.length]
    found.set(parts[0], `${base}${sep}${parts[0]}`)
  }
  return [...found]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([name, path]) => ({ name, path }))
}
