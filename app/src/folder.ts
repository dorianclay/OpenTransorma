// The Files tab's data: the Library's root folder as a tree. Each folder, once
// expanded, shows its subfolders (with their song counts) and then the songs directly
// in it, read from the Library Database: a folder's listing when it is expanded, and
// its songs a page at a time as their rows scroll into view. Folders are relative to
// the root folder and `/`-separated; '' is the root folder itself.
//
// The tree is laid out as a list of segments (a folder row, or a run of a folder's song
// rows), so a row is found by binary search and a 100k-song tree never becomes 100k
// objects. Which folders are expanded is remembered on this device, per Library.
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import * as api from './api'
import type { SongRow, Subfolder } from './api'
import { usePersistentState } from './persist'
import { onSongsChanged } from './songsChanged'

export const PAGE_SIZE = 200

/** One level of the tree: what a folder holds. */
export type Listing = { subfolders: Subfolder[]; files: number }

export type Segment =
  | { kind: 'folder'; start: number; path: string; name: string; depth: number; songs: number; expanded: boolean }
  | { kind: 'files'; start: number; folder: string; depth: number; count: number }

export type TreeRow =
  | { kind: 'folder'; path: string; name: string; depth: number; songs: number; expanded: boolean; loading: boolean }
  /** A song row: `index` is its position among the songs directly in `folder`. */
  | { kind: 'song'; folder: string; index: number; depth: number; song: SongRow | undefined }

/**
 * The tree's rows as segments, from the root folder down through every expanded folder
 * whose listing is known. `missing` lists the expanded folders on the way that still
 * need their listing.
 */
export function layout(
  rootName: string,
  root: Listing,
  listings: ReadonlyMap<string, Listing>,
  expanded: ReadonlySet<string>,
): { segments: Segment[]; count: number; missing: string[] } {
  const segments: Segment[] = []
  const missing: string[] = []
  let at = 0
  const visit = (path: string, name: string, depth: number, songs: number, listing: Listing | undefined) => {
    const open = expanded.has(path)
    segments.push({ kind: 'folder', start: at++, path, name, depth, songs, expanded: open })
    if (!open) return
    if (!listing) {
      missing.push(path)
      return
    }
    for (const sub of listing.subfolders) {
      const inner = subfolder(path, sub.name)
      visit(inner, sub.name, depth + 1, sub.songs, listings.get(inner))
    }
    if (listing.files > 0) {
      segments.push({ kind: 'files', start: at, folder: path, depth: depth + 1, count: listing.files })
      at += listing.files
    }
  }
  visit('', rootName, 0, root.subfolders.reduce((n, f) => n + f.songs, root.files), root)
  return { segments, count: at, missing }
}

/** The segment holding row `index` (the last one starting at or before it). */
export function segmentAt(segments: readonly Segment[], index: number): Segment | undefined {
  let lo = 0
  let hi = segments.length - 1
  if (hi < 0 || index < 0) return undefined
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1
    if (segments[mid].start <= index) lo = mid
    else hi = mid - 1
  }
  return segments[lo]
}

/** The row of the folder `path`, if it is in the tree (its folders above are expanded). */
export function folderSegment(segments: readonly Segment[], path: string): (Segment & { kind: 'folder' }) | undefined {
  return segments.find((s): s is Segment & { kind: 'folder' } => s.kind === 'folder' && s.path === path)
}

/** A folder inside `folder`. */
export function subfolder(folder: string, name: string): string {
  return folder ? `${folder}/${name}` : name
}

/** The folder holding a file, relative to the root folder. */
export function parentFolder(relPath: string): string {
  const cut = relPath.lastIndexOf('/')
  return cut > 0 ? relPath.slice(0, cut) : ''
}

/** The folders from the root folder down to `folder`, both included. */
export function ancestors(folder: string): string[] {
  const out = ['']
  let path = ''
  for (const part of folder.split('/').filter(Boolean)) {
    path = subfolder(path, part)
    out.push(path)
  }
  return out
}

const isExpandedMap = (v: unknown): v is Record<string, string[]> =>
  typeof v === 'object' &&
  v !== null &&
  !Array.isArray(v) &&
  Object.values(v).every((list) => Array.isArray(list) && list.every((p) => typeof p === 'string'))

export type FileTree = {
  /** The root folder's name, once its listing is known. */
  rootName: string | null
  /** Every song in the Library (null until known). */
  total: number | null
  /** How many rows the tree shows. */
  count: number
  /** The root folder and every expanded folder on the way are listed: the tree has its full length. */
  settled: boolean
  segments: readonly Segment[]
  rowAt: (index: number) => TreeRow | undefined
  /** Load the song pages covering rows start..end (inclusive). */
  need: (start: number, end: number) => void
  /** Expands or collapses a folder, remembering it. */
  setExpanded: (path: string, open: boolean) => void
  /** Expands a folder and every folder above it. */
  expandTo: (path: string) => void
  /** The row of a song among those loaded, or -1. */
  indexOfSong: (id: string) => number
  error: string | null
}

/**
 * The Files tree of the open Library `libraryId`. Mount it again (a React key) when
 * another Library opens.
 */
export function useFileTree(libraryId: string): FileTree {
  const [saved, setSaved] = usePersistentState<Record<string, string[]>>('files.expanded', {}, isExpandedMap)
  const savedHere = saved[libraryId]
  const expanded = useMemo(() => new Set(savedHere ?? []), [savedHere])
  const [rootName, setRootName] = useState<string | null>(null)
  const [listings, setListings] = useState<ReadonlyMap<string, Listing>>(new Map())
  const [pages, setPages] = useState<ReadonlyMap<string, ReadonlyMap<number, SongRow[]>>>(new Map())
  const [error, setError] = useState<string | null>(null)
  // Bumped when Songs change, so answers to older requests are dropped.
  const generation = useRef(0)
  const askedListings = useRef(new Set<string>())
  const askedPages = useRef(new Set<string>())
  const visible = useRef<[number, number]>([0, 0])

  const root = listings.get('')
  const tree = useMemo(
    () => (root && rootName !== null ? layout(rootName, root, listings, expanded) : null),
    [root, rootName, listings, expanded],
  )
  const segments = useMemo(() => tree?.segments ?? [], [tree])

  const loadListing = useCallback((folder: string) => {
    const gen = generation.current
    askedListings.current.add(folder)
    api.folderListing(folder).then(
      (found) => {
        if (gen !== generation.current) return
        if (folder === '') setRootName(found.rootName)
        setListings((l) => new Map(l).set(folder, { subfolders: found.subfolders, files: found.files }))
        setError(null)
      },
      (e) => {
        if (gen === generation.current) setError(String(e))
      },
    )
  }, [])

  const loadPage = useCallback((folder: string, page: number) => {
    const gen = generation.current
    askedPages.current.add(`${page}:${folder}`)
    api.folderPage(folder, page * PAGE_SIZE, PAGE_SIZE).then(
      (rows) => {
        if (gen !== generation.current) return
        setPages((all) => new Map(all).set(folder, new Map(all.get(folder)).set(page, rows)))
      },
      (e) => {
        if (gen === generation.current) setError(String(e))
      },
    )
  }, [])

  // The root folder's listing, and that of every expanded folder in view.
  const missing = tree?.missing
  useEffect(() => {
    for (const folder of root ? (missing ?? []) : ['']) {
      if (!askedListings.current.has(folder)) loadListing(folder)
    }
  }, [root, missing, loadListing])

  const need = useCallback(
    (start: number, end: number) => {
      visible.current = [start, end]
      for (let s = segments.indexOf(segmentAt(segments, start)!); s >= 0 && s < segments.length; s++) {
        const seg = segments[s]
        if (seg.start > end) break
        if (seg.kind !== 'files') continue
        const from = Math.max(start, seg.start) - seg.start
        const to = Math.min(end, seg.start + seg.count - 1) - seg.start
        for (let page = Math.floor(from / PAGE_SIZE); page <= Math.floor(to / PAGE_SIZE); page++) {
          if (!askedPages.current.has(`${page}:${seg.folder}`)) loadPage(seg.folder, page)
        }
      }
    },
    [segments, loadPage],
  )

  // New, newly read and edited Songs: read again what is on screen, keeping what is
  // shown until the new answers arrive, so nothing collapses or jumps.
  const latest = useRef({ segments, need })
  useEffect(() => {
    latest.current = { segments, need }
  })
  useEffect(
    () =>
      onSongsChanged(() => {
        generation.current++
        askedListings.current = new Set()
        askedPages.current = new Set()
        const shown = new Set([''])
        for (const seg of latest.current.segments) if (seg.kind === 'folder' && seg.expanded) shown.add(seg.path)
        // Listings of folders out of view are read again when they come back into it.
        setListings((l) => new Map([...l].filter(([folder]) => shown.has(folder))))
        setPages((p) => new Map([...p].filter(([folder]) => shown.has(folder))))
        for (const folder of shown) loadListing(folder)
        latest.current.need(...visible.current)
      }),
    [loadListing],
  )

  const setExpanded = useCallback(
    (path: string, open: boolean) =>
      setSaved((all) => {
        const now = new Set(all[libraryId] ?? [])
        if (open === now.has(path)) return all
        if (open) now.add(path)
        else now.delete(path)
        return { ...all, [libraryId]: [...now] }
      }),
    [setSaved, libraryId],
  )

  const expandTo = useCallback(
    (path: string) =>
      setSaved((all) => {
        const now = new Set(all[libraryId] ?? [])
        const before = now.size
        for (const folder of ancestors(path)) now.add(folder)
        return now.size === before ? all : { ...all, [libraryId]: [...now] }
      }),
    [setSaved, libraryId],
  )

  const rowAt = useCallback(
    (index: number): TreeRow | undefined => {
      const seg = segmentAt(segments, index)
      if (!seg) return undefined
      if (seg.kind === 'folder') {
        if (seg.start !== index) return undefined
        const { path, name, depth, songs, expanded: open } = seg
        return { kind: 'folder', path, name, depth, songs, expanded: open, loading: open && !listings.has(path) }
      }
      const i = index - seg.start
      if (i >= seg.count) return undefined
      const song = pages.get(seg.folder)?.get(Math.floor(i / PAGE_SIZE))?.[i % PAGE_SIZE]
      return { kind: 'song', folder: seg.folder, index: i, depth: seg.depth, song }
    },
    [segments, listings, pages],
  )

  const indexOfSong = useCallback(
    (id: string) => {
      for (const seg of segments) {
        if (seg.kind !== 'files') continue
        for (const [page, rows] of pages.get(seg.folder) ?? []) {
          const i = rows.findIndex((s) => s.id === id)
          if (i >= 0 && page * PAGE_SIZE + i < seg.count) return seg.start + page * PAGE_SIZE + i
        }
      }
      return -1
    },
    [segments, pages],
  )

  return {
    rootName,
    total: root ? root.subfolders.reduce((n, f) => n + f.songs, root.files) : null,
    count: tree?.count ?? 0,
    settled: tree !== null && tree.missing.length === 0,
    segments,
    rowAt,
    need,
    setExpanded,
    expandTo,
    indexOfSong,
    error,
  }
}
