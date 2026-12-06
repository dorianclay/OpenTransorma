// The Crate's counts, kept outside React so the tab's badge and the Crate page share
// them. The overview can take most of a second on a big Library, so it is read in the
// background and nothing waits for it: the badge shows the last counts until new ones
// arrive. It is read again at once when the Crate changes (`crate-changed`), and at most
// once every QUIET_MS while Songs or the Library change (a scan sends those batch after
// batch). Only one read runs at a time; changes during it ask for one more.
//
// `generation` goes up with every reason to read again, so the Crate page's item lists
// can follow the same events.
import { useSyncExternalStore } from 'react'
import * as app from '../api'
import * as api from './api'
import type { Overview } from './api'

/** The least time between two reads caused by Songs or the Library changing. */
export const QUIET_MS = 5000

export type CrateState = { overview: Overview | null; generation: number }

let state: CrateState = { overview: null, generation: 0 }
const watchers = new Set<() => void>()
let stopListening: (() => void) | null = null

let reading = false
let readAgain = false
let lastRead = 0
let timer: ReturnType<typeof setTimeout> | null = null
/** Goes up each time listening starts again, so an older answer is dropped. */
let session = 0

function set(change: Partial<CrateState>) {
  state = { ...state, ...change }
  watchers.forEach((notify) => notify())
}

function read() {
  if (reading) {
    readAgain = true
    return
  }
  reading = true
  lastRead = Date.now()
  const asked = session
  const answer = (overview: Overview | null) => {
    // Only while the same listeners are there (not after the last one left).
    if (asked === session && stopListening) set({ overview })
  }
  // Through a resolved promise, so a failure to even ask counts as no answer.
  Promise.resolve()
    .then(api.overview)
    .then(
      (overview) => answer(overview ?? null),
      // No Library open (or it closed): nothing to count.
      () => answer(null),
    )
    .finally(() => {
      reading = false
      if (readAgain && stopListening) {
        readAgain = false
        read()
      }
    })
}

/** Reads the counts again: at once when `now`, else when things have been quiet. */
export function refreshCrate(now = true) {
  if (now) {
    if (timer) clearTimeout(timer)
    timer = null
    set({ generation: state.generation + 1 })
    read()
    return
  }
  if (timer) return
  timer = setTimeout(
    () => {
      timer = null
      set({ generation: state.generation + 1 })
      read()
    },
    Math.max(0, lastRead + QUIET_MS - Date.now()),
  )
}

function start() {
  session++
  const stops = [
    api.onCrateChanged(() => refreshCrate(true)),
    app.on('songs-changed', () => refreshCrate(false)),
    app.on('playlists-changed', () => refreshCrate(false)),
    app.on('library-status', (s) => {
      if (s.state !== 'open') set({ overview: null })
      refreshCrate(false)
    }),
  ]
  stopListening = () => stops.forEach((stop) => stop())
  read()
}

function subscribe(notify: () => void) {
  watchers.add(notify)
  if (!stopListening) start()
  return () => {
    watchers.delete(notify)
    if (watchers.size === 0 && stopListening) {
      stopListening()
      stopListening = null
      if (timer) clearTimeout(timer)
      timer = null
      readAgain = false
      state = { overview: null, generation: 0 }
    }
  }
}

/** The Crate's counts (null until read, or with no Library open), read in the background. */
export function useCrate(): CrateState {
  return useSyncExternalStore(subscribe, () => state)
}
