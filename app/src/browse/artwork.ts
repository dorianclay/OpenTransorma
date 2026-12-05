// Album artwork for tiles and page headers: the artwork embedded in a cover Song's
// file, read once per Song and kept as an object URL while the app runs (up to
// CACHE_SIZE of them, the least recently used going first). Cloud-only and Missing
// files have none to show: reading them would download them.
import { useEffect, useState } from 'react'
import * as api from '../api'

const CACHE_SIZE = 400

/** Song id → object URL, or null when the file has no artwork to show. */
const cache = new Map<string, string | null>()
const pending = new Map<string, Promise<string | null>>()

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
    found = api.songArtwork(id).then(
      (bytes) => (bytes && bytes.byteLength > 0 ? URL.createObjectURL(new Blob([bytes])) : null),
      () => null,
    )
    found.then(
      (url) => {
        pending.delete(id)
        remember(id, url)
      },
      () => pending.delete(id),
    )
    pending.set(id, found)
  }
  return found
}

/** The artwork of a cover Song as an image URL, or null (none, or still loading). */
export function useArtwork(cover: string | null): string | null {
  const [loaded, setLoaded] = useState<{ id: string; url: string | null } | null>(null)
  useEffect(() => {
    if (!cover || cache.has(cover)) return
    let live = true
    artwork(cover).then((url) => live && setLoaded({ id: cover, url }))
    return () => {
      live = false
    }
  }, [cover])
  if (!cover) return null
  if (cache.has(cover)) return cache.get(cover) ?? null
  return loaded?.id === cover ? loaded.url : null
}

/** Up to two initials, for a tile with no artwork. */
export function initials(name: string): string {
  const words = name.split(/\s+/).filter((w) => /\p{L}|\p{N}/u.test(w))
  return words
    .slice(0, 2)
    .map((w) => [...w][0].toUpperCase())
    .join('')
}

/** Forgets these Songs' artwork (their cover was just changed), so it is read again. */
export function forgetArtwork(ids: string[]) {
  // Not revoked: a page may still be showing it.
  for (const id of ids) cache.delete(id)
}
