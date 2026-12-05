// Loading Browse data from the Library: a whole page's data (`useLoad`), or a long
// list a page at a time as rows scroll into view (`usePaged`). Both read again when
// Songs change (the `songs-changed` event), at most once a second.
import { useCallback, useEffect, useRef, useState } from 'react'
import * as api from '../api'

export const PAGE_SIZE = 200
const REFRESH_MS = 1000

/** Calls `reload` when Songs change, at most once every REFRESH_MS. */
export function useSongsChanged(reload: () => void) {
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | null = null
    const stop = api.on('songs-changed', () => {
      timer ??= setTimeout(() => {
        timer = null
        reload()
      }, REFRESH_MS)
    })
    return () => {
      stop()
      if (timer) clearTimeout(timer)
    }
  }, [reload])
}

export type Loaded<T> = { data: T | null; loading: boolean; error: string | null }

/**
 * The result of `load`, run again whenever `load` changes (memoise it on what it
 * depends on) and when Songs change. A command that answers nothing counts as null.
 */
export function useLoad<T>(load: () => Promise<T | null | undefined>): Loaded<T> {
  const [state, setState] = useState<Loaded<T> & { for: unknown }>({ data: null, loading: true, error: null, for: load })
  const generation = useRef(0)

  const run = useCallback(() => {
    const gen = ++generation.current
    load().then(
      (data) => gen === generation.current && setState({ data: data ?? null, loading: false, error: null, for: load }),
      (e) => gen === generation.current && setState((s) => ({ ...s, loading: false, error: String(e), for: load })),
    )
  }, [load])

  useEffect(() => {
    run()
    const gen = generation
    return () => {
      gen.current++
    }
  }, [run])
  useSongsChanged(run)

  // Until the new `load` answers, show nothing from the old one.
  if (state.for !== load) return { data: null, loading: true, error: null }
  return { data: state.data, loading: state.loading, error: state.error }
}

export type Paged<T> = {
  count: number
  /** The item at a position, or undefined while its page loads. */
  rowAt: (index: number) => T | undefined
  /** Load the pages covering positions start..end (inclusive). */
  need: (start: number, end: number) => void
  loading: boolean
  error: string | null
}

/**
 * A list read a page at a time: `count` says how long it is, `page` reads `limit`
 * items from `offset`. Starts over when either changes (memoise them).
 */
export function usePaged<T>(
  count: () => Promise<number>,
  page: (offset: number, limit: number) => Promise<T[]>,
): Paged<T> {
  const [total, setTotal] = useState<{ n: number; for: unknown } | null>(null)
  const [pages, setPages] = useState<Map<number, T[]>>(new Map())
  const [error, setError] = useState<string | null>(null)
  const generation = useRef(0)
  const requested = useRef(new Set<number>())
  const visible = useRef<[number, number]>([0, 0])

  const loadPage = useCallback(
    (n: number, gen: number) => {
      requested.current.add(n)
      page(n * PAGE_SIZE, PAGE_SIZE).then(
        (rows) => gen === generation.current && setPages((p) => new Map(p).set(n, rows ?? [])),
        (e) => gen === generation.current && setError(String(e)),
      )
    },
    [page],
  )

  const pagesIn = (start: number, end: number) => {
    const out = []
    for (let n = Math.floor(start / PAGE_SIZE); n <= Math.floor(end / PAGE_SIZE); n++) out.push(n)
    return out
  }

  const need = useCallback(
    (start: number, end: number) => {
      visible.current = [start, end]
      for (const n of pagesIn(start, end)) if (!requested.current.has(n)) loadPage(n, generation.current)
    },
    [loadPage],
  )

  const reload = useCallback(
    (keepRows: boolean) => {
      const gen = ++generation.current
      requested.current = new Set()
      if (!keepRows) setPages(new Map())
      count().then(
        (n) => {
          if (gen !== generation.current) return
          setTotal({ n: n ?? 0, for: count })
          setError(null)
          for (const p of pagesIn(...visible.current)) loadPage(p, gen)
        },
        (e) => {
          if (gen !== generation.current) return
          setTotal({ n: 0, for: count })
          setError(String(e))
        },
      )
    },
    [count, loadPage],
  )

  useEffect(() => {
    visible.current = [0, 0]
    // Reading from the Library is the external system this effect syncs with.
    // oxlint-disable-next-line react/set-state-in-effect
    reload(false)
    const gen = generation
    return () => {
      gen.current++
    }
  }, [reload])
  const refresh = useCallback(() => reload(true), [reload])
  useSongsChanged(refresh)

  const rowAt = useCallback((index: number) => pages.get(Math.floor(index / PAGE_SIZE))?.[index % PAGE_SIZE], [pages])
  const current = total?.for === count
  return { count: current ? total.n : 0, rowAt, need, loading: !current, error }
}
