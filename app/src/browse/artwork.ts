// Album artwork for tiles and page headers: the artwork embedded in a cover Song's
// file, read once per Song and kept as an object URL while the app runs (up to
// CACHE_SIZE of them, the least recently used going first). Cloud-only and Missing
// files have none to show: reading them would download them.
//
// A Song's artwork has a version, bumped when its cover changes (`forgetArtwork`, called
// for every `songs-changed` that names covers, so Undo and the Crate's fixes count too):
// whatever shows it reads it again at once, keeping the old picture until then.
import { useEffect, useState, useSyncExternalStore } from 'react'
import * as api from '../api'

const CACHE_SIZE = 400

/** Song id → object URL, or null when the file has no artwork to show. */
const cache = new Map<string, string | null>()
const pending = new Map<string, Promise<string | null>>()
/** Song id → how many times its cover changed while the app runs. */
const versions = new Map<string, number>()
const watchers = new Set<() => void>()

function watch(onChange: () => void): () => void {
  watchers.add(onChange)
  return () => watchers.delete(onChange)
}

/**
 * Forgets the artwork of every Song whose cover a save changed (`songs-changed` names
 * them), for as long as the app runs: mounted once, at the top.
 */
export function useCoverChanges() {
  useEffect(
    () =>
      api.on('songs-changed', (changed) => {
        if (changed?.covers.length) forgetArtwork(changed.covers)
      }),
    [],
  )
}

/** How many times this Song's cover changed: a key for what shows it. */
export function useArtworkVersion(id: string | null): number {
  return useSyncExternalStore(watch, () => (id ? (versions.get(id) ?? 0) : 0))
}

function remember(id: string, url: string | null) {
  cache.delete(id)
  cache.set(id, url)
  while (cache.size > CACHE_SIZE) {
    const [oldest, old] = cache.entries().next().value as [string, string | null]
    cache.delete(oldest)
    if (old) URL.revokeObjectURL(old)
  }
}

function artwork(id: string): Promise<string | null> {
  let found = pending.get(id)
  if (!found) {
    const version = versions.get(id) ?? 0
    const read = api.songArtwork(id).then(
      (bytes) => (bytes && bytes.byteLength > 0 ? URL.createObjectURL(new Blob([bytes])) : null),
      () => null,
    )
    found = read
    read.then(
      (url) => {
        if (pending.get(id) === read) pending.delete(id)
        // Read before the cover changed: not kept.
        if ((versions.get(id) ?? 0) === version) remember(id, url)
      },
      () => pending.get(id) === read && pending.delete(id),
    )
    pending.set(id, read)
  }
  return found
}

/** The artwork of a cover Song as an image URL, or null (none, or still loading). */
export function useArtwork(cover: string | null): string | null {
  return useArtworkRead(cover) ?? null
}

/**
 * The artwork of a cover Song as an image URL, null when it has none, or undefined
 * while it is read (no cover counts as none).
 */
export function useArtworkRead(cover: string | null): string | null | undefined {
  const version = useArtworkVersion(cover)
  const [loaded, setLoaded] = useState<{ id: string; version: number; url: string | null } | null>(null)
  useEffect(() => {
    if (!cover || cache.has(cover)) return
    let live = true
    artwork(cover).then((url) => live && setLoaded({ id: cover, version, url }))
    return () => {
      live = false
    }
  }, [cover, version])
  if (!cover) return null
  if (cache.has(cover)) return cache.get(cover) ?? null
  // While a changed cover is read again, the old one stays.
  return loaded?.id === cover ? loaded.url : undefined
}

/** Up to two initials, for a tile with no artwork. */
export function initials(name: string): string {
  const words = name.split(/\s+/).filter((w) => /\p{L}|\p{N}/u.test(w))
  return words
    .slice(0, 2)
    .map((w) => [...w][0].toUpperCase())
    .join('')
}

/**
 * Forgets these Songs' artwork (their cover was just changed): everything showing it
 * reads it again at once.
 */
export function forgetArtwork(ids: string[]) {
  if (ids.length === 0) return
  for (const id of ids) {
    // Not revoked: it stays on screen until the new one is read.
    cache.delete(id)
    pending.delete(id)
    versions.set(id, (versions.get(id) ?? 0) + 1)
  }
  for (const onChange of watchers) onChange()
}
