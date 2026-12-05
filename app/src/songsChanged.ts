// Reading Songs again when they change (the `songs-changed` event). A tag edit must
// show everywhere at once, while a scan sends the event batch after batch: so a view
// reads again right away, then at most once every REFRESH_MS while events keep coming,
// with one last read after the last of them.
import { useEffect, useRef } from 'react'
import * as api from './api'
import type { SongsChanged } from './api'

export const REFRESH_MS = 1000

/**
 * Calls `run` when Songs change: at once, then at most once every REFRESH_MS (the
 * events in between are merged into one call at the end of the wait). Returns the
 * function that stops listening.
 */
export function onSongsChanged(run: (changed: SongsChanged | null) => void): () => void {
  let timer: ReturnType<typeof setTimeout> | null = null
  // Events that arrived while waiting: null once any of them didn't say which Songs.
  let waiting: SongsChanged | null | undefined
  const wait = () => {
    timer = setTimeout(() => {
      timer = null
      if (waiting === undefined) return
      const changed = waiting
      waiting = undefined
      run(changed)
      wait()
    }, REFRESH_MS)
  }
  const stop = api.on('songs-changed', (changed) => {
    if (timer === null) {
      run(changed)
      wait()
    } else {
      waiting = waiting === undefined ? changed : merge(waiting, changed)
    }
  })
  return () => {
    stop()
    if (timer) clearTimeout(timer)
  }
}

function merge(a: SongsChanged | null, b: SongsChanged | null): SongsChanged | null {
  if (!a || !b) return null
  return { songs: [...a.songs, ...b.songs], covers: [...a.covers, ...b.covers] }
}

/** Whether a change concerns the Song `id` (an event that doesn't say concerns all). */
export function concerns(changed: SongsChanged | null, id: string): boolean {
  return !changed || changed.songs.includes(id) || changed.covers.includes(id)
}

/** Calls `reload` when Songs change, as `onSongsChanged` does, while mounted. */
export function useSongsChanged(reload: (changed: SongsChanged | null) => void) {
  // The newest `reload`, so listening doesn't start over with every render.
  const latest = useRef(reload)
  useEffect(() => {
    latest.current = reload
  })
  useEffect(() => onSongsChanged((changed) => latest.current(changed)), [])
}
