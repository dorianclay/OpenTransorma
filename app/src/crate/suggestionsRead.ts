// Reading online lookup's suggestions for the Crate's "Suggested tags" group, again
// whenever they may have changed: lookup stored new ones or dismissed some
// (`lookup-suggestions-changed`), a save changed Songs (their suggestions are hidden
// until looked up again), or a Library opened or closed.
import { useCallback, useEffect, useRef, useState } from 'react'
import * as app from '../api'
import type { LibraryStatus } from '../api'
import * as lookup from '../lookup/api'
import { onSongsChanged } from '../songsChanged'

/** Calls `reload` when the suggestions may have changed, while mounted. */
function useSuggestionsChanged(reload: () => void) {
  const latest = useRef(reload)
  useEffect(() => {
    latest.current = reload
  })
  useEffect(() => {
    let library: LibraryStatus['state'] | null = null
    const stops = [
      app.on('lookup-suggestions-changed', () => latest.current()),
      // A save hides the Song's suggestions (its file changed): read them again.
      onSongsChanged(() => latest.current()),
      app.on('library-status', (s) => {
        if (s.state !== library) {
          library = s.state
          latest.current()
        }
      }),
    ]
    return () => stops.forEach((stop) => stop())
  }, [])
}

/** Reads `ask` now and whenever the suggestions change; the newest answer wins. */
export function useRead<T>(ask: () => Promise<T>): { value: T | null; error: string | null; reload: () => void } {
  const [state, setState] = useState<{ value: T | null; error: string | null }>({ value: null, error: null })
  const asked = useRef(0)
  const reload = useCallback(() => {
    const n = ++asked.current
    Promise.resolve()
      .then(ask)
      .then(
        (value) => n === asked.current && setState({ value: value ?? null, error: null }),
        (e) => n === asked.current && setState({ value: null, error: String(e) }),
      )
  }, [ask])
  useEffect(reload, [reload])
  useSuggestionsChanged(reload)
  return { ...state, reload }
}

const askCount = () => lookup.suggestions(0, 0)

/** The header's count: how many suggestions are on offer. */
export function useSuggestionCount(): number | null {
  const { value } = useRead(askCount)
  return value?.total ?? null
}
