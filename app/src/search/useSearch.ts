// Searching as the user types: waits for a short pause in typing, and keeps only
// the answer to the newest query, however the answers arrive.
import { useEffect, useRef, useState } from 'react'
import * as api from '../api'
import type { Limits, SearchView } from './api'
import { searchLibrary } from './api'

/**
 * How long typing must pause before searching. Under a keystroke's spacing for
 * most typing, so results follow every key; a burst of keys costs one search.
 */
export const TYPING_PAUSE_MS = 60

/** How soon after Songs change the results are looked up again, at most. */
const REFRESH_MS = 1000

export type Search = {
  /** The newest answer, for `query`, which may be a few keys behind what was typed. */
  view: SearchView | null
  query: string
  error: string | null
}

const NOTHING: Search = { view: null, query: '', error: null }

/**
 * Searches for `query` (trimmed) once typing pauses for `pauseMs`. While a newer
 * query is on its way, the last answer stays, so the results don't flicker.
 * With `latestOnly`, searches the Library thread hasn't started yet are skipped
 * when a newer one arrives. With `refresh`, searches again when Songs change.
 */
export function useSearch(
  query: string,
  limits: Limits,
  { pauseMs = TYPING_PAUSE_MS, latestOnly = false, refresh = false, enabled = true } = {},
): Search {
  const [found, setFound] = useState<Search>(NOTHING)
  const latest = useRef(0)
  const [version, setVersion] = useState(0)
  const q = query.trim()

  useEffect(() => {
    const mine = ++latest.current
    if (!q || !enabled) return
    const timer = setTimeout(() => {
      searchLibrary(q, limits, latestOnly).then(
        (view) => {
          // Overtaken: a newer search is (or was) on its way.
          if (mine !== latest.current || view === null) return
          setFound({ view, query: q, error: null })
        },
        (e) => {
          if (mine === latest.current) setFound({ view: null, query: q, error: String(e) })
        },
      )
    }, pauseMs)
    return () => clearTimeout(timer)
  }, [q, limits, latestOnly, pauseMs, enabled, version])

  useEffect(() => {
    if (!refresh || !enabled) return
    let timer: ReturnType<typeof setTimeout> | null = null
    const stop = api.on('songs-changed', () => {
      timer ??= setTimeout(() => {
        timer = null
        setVersion((v) => v + 1)
      }, REFRESH_MS)
    })
    return () => {
      stop()
      if (timer) clearTimeout(timer)
    }
  }, [refresh, enabled])

  return q && enabled ? found : NOTHING
}
