// The Files view's data: one folder of the Library's Root Folder, its subfolders,
// and its Songs (subfolders included), loaded a page at a time from the Library
// Database as rows scroll into view. Folders are relative to the Root Folder and
// `/`-separated; '' is the Root Folder itself.
import { useCallback, useEffect, useRef, useState } from 'react'
import * as api from './api'
import type { SongRow } from './api'

export const PAGE_SIZE = 200
/** Songs arrive in batches while Tags are read; re-read at most this often. */
const REFRESH_MS = 1000

export type FolderSongs = {
  rootName: string | null
  count: number
  subfolders: string[]
  /** The Song at a position, or undefined while its page loads. */
  rowAt: (index: number) => SongRow | undefined
  /** Load the pages covering positions start..end (inclusive). */
  need: (start: number, end: number) => void
  loading: boolean
  error: string | null
}

/**
 * Songs of `folder` in the open Library. `libraryKey` changes when another Library
 * opens, which starts over.
 */
export function useFolderSongs(folder: string, libraryKey: string | null): FolderSongs {
  const [listing, setListing] = useState<api.FolderListing | null>(null)
  const [pages, setPages] = useState<Map<number, SongRow[]>>(new Map())
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string | null>(null)
  // Bumped on every reload, so late answers for an older one are dropped.
  const generation = useRef(0)
  const requested = useRef(new Set<number>())
  const visible = useRef<[number, number]>([0, 0])

  const loadPage = useCallback(
    (page: number, gen: number) => {
      requested.current.add(page)
      api.folderPage(folder, page * PAGE_SIZE, PAGE_SIZE).then(
        (rows) => {
          if (gen === generation.current) setPages((p) => new Map(p).set(page, rows))
        },
        (e) => {
          if (gen === generation.current) setError(String(e))
        },
      )
    },
    [folder],
  )

  const need = useCallback(
    (start: number, end: number) => {
      visible.current = [start, end]
      for (let page = Math.floor(start / PAGE_SIZE); page <= Math.floor(end / PAGE_SIZE); page++) {
        if (!requested.current.has(page)) loadPage(page, generation.current)
      }
    },
    [loadPage],
  )

  const reload = useCallback(
    async (keepRows: boolean) => {
      const gen = ++generation.current
      requested.current = new Set()
      if (!keepRows) {
        setPages(new Map())
        setLoading(true)
      }
      try {
        const found = await api.folderListing(folder)
        if (gen !== generation.current) return
        setListing(found)
        setError(null)
        const [start, end] = visible.current
        for (let page = Math.floor(start / PAGE_SIZE); page <= Math.floor(end / PAGE_SIZE); page++) {
          loadPage(page, gen)
        }
      } catch (e) {
        if (gen !== generation.current) return
        setListing(null)
        setError(String(e))
      } finally {
        if (gen === generation.current) setLoading(false)
      }
    },
    [folder, loadPage],
  )

  useEffect(() => {
    if (libraryKey === null) {
      // Nothing to show (see below); drop answers still on their way.
      generation.current++
      return
    }
    visible.current = [0, 0]
    // Loading from the Library is the external system this effect syncs with; it
    // clears the old folder's rows first.
    // oxlint-disable-next-line react/set-state-in-effect
    reload(false)
  }, [libraryKey, reload])

  // New and newly read Songs: re-read what is on screen, now and then.
  useEffect(() => {
    if (libraryKey === null) return
    let timer: ReturnType<typeof setTimeout> | null = null
    const stop = api.on('songs-changed', () => {
      timer ??= setTimeout(() => {
        timer = null
        reload(true)
      }, REFRESH_MS)
    })
    return () => {
      stop()
      if (timer) clearTimeout(timer)
    }
  }, [libraryKey, reload])

  const rowAt = useCallback(
    (index: number) => pages.get(Math.floor(index / PAGE_SIZE))?.[index % PAGE_SIZE],
    [pages],
  )

  if (libraryKey === null) {
    return { rootName: null, count: 0, subfolders: [], rowAt: () => undefined, need, loading: false, error: null }
  }
  return {
    rootName: listing?.rootName ?? null,
    count: listing?.count ?? 0,
    subfolders: listing?.subfolders ?? [],
    rowAt,
    need,
    loading,
    error,
  }
}

/** The folders from the Root Folder down to `folder`, each with its name. */
export function breadcrumbs(rootName: string, folder: string): { name: string; folder: string }[] {
  const crumbs = [{ name: rootName, folder: '' }]
  let path = ''
  for (const part of folder.split('/').filter(Boolean)) {
    path = path ? `${path}/${part}` : part
    crumbs.push({ name: part, folder: path })
  }
  return crumbs
}

/** A folder inside `folder`. */
export function subfolder(folder: string, name: string): string {
  return folder ? `${folder}/${name}` : name
}

/** The folder holding a file, relative to the Root Folder. */
export function parentFolder(relPath: string): string {
  const cut = relPath.lastIndexOf('/')
  return cut > 0 ? relPath.slice(0, cut) : ''
}
