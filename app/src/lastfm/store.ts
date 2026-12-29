// Last.fm's status, kept outside React so Settings, the top bar's badge and the toast
// share it. Read once, then kept up to date by the `lastfm-status` event.
import { listen } from '@tauri-apps/api/event'
import { useSyncExternalStore } from 'react'
import { lastfmStatus } from './api'
import type { LastfmView } from './api'

let view: LastfmView | null = null
const watchers = new Set<() => void>()
let stopListening: (() => void) | null = null
/** Goes up with every view set, so an answer older than an event is dropped. */
let version = 0

function set(next: LastfmView | null) {
  version++
  view = next
  watchers.forEach((notify) => notify())
}

/** Reads the status again. Resolves to it, or null when it can't be read. */
export async function refreshLastfm(): Promise<LastfmView | null> {
  const asked = version
  try {
    const now = (await lastfmStatus()) ?? null
    if (asked === version && stopListening) set(now)
    return now
  } catch {
    return null
  }
}

function start() {
  let gone = false
  let unlisten: (() => void) | undefined
  stopListening = () => {
    gone = true
    unlisten?.()
  }
  // Read once listening, so nothing that changes in between is missed.
  void listen<LastfmView>('lastfm-status', (e) => {
    if (!gone && e?.payload) set(e.payload)
  })
    .then((stop) => {
      if (gone) stop()
      else unlisten = stop
    })
    .catch(() => {})
    .then(() => {
      if (!gone) void refreshLastfm()
    })
}

function subscribe(notify: () => void) {
  watchers.add(notify)
  if (!stopListening) start()
  return () => {
    watchers.delete(notify)
    if (watchers.size > 0) return
    stopListening?.()
    stopListening = null
    version++
    view = null
  }
}

/** Last.fm's status; null until it is read. */
export function useLastfm(): LastfmView | null {
  return useSyncExternalStore(subscribe, () => view)
}
