// The user's choices for the waveform, kept outside React so Settings and the player
// bar share them, and the waveforms themselves as the worker finishes them.
import { listen } from '@tauri-apps/api/event'
import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { saveWaveformSettings, waveform, waveformSettings } from './api'
import type { Wave, WaveformSettings } from './api'

type State = {
  /** Null until they are read. */
  settings: WaveformSettings | null
  /** Why they couldn't be read or saved. */
  error: string | null
}

const UNREAD: State = { settings: null, error: null }

let state = UNREAD
const watchers = new Set<() => void>()
/** Saves go one after another, so an older choice never lands last. */
let saving: Promise<void> = Promise.resolve()

function set(next: Partial<State>) {
  state = { ...state, ...next }
  watchers.forEach((notify) => notify())
}

function subscribe(notify: () => void) {
  watchers.add(notify)
  if (watchers.size === 1) {
    waveformSettings().then(
      (settings) => {
        if (watchers.size > 0 && state.settings === null) set({ settings: settings ?? null })
      },
      (e: unknown) => watchers.size > 0 && set({ error: String(e) }),
    )
  }
  return () => {
    watchers.delete(notify)
    if (watchers.size === 0) state = UNREAD
  }
}

export function useWaveformSettings(): State {
  return useSyncExternalStore(subscribe, () => state)
}

/** Applies a choice at once, and saves it on this device. */
export function changeWaveform(change: Partial<WaveformSettings>) {
  if (!state.settings) return
  const settings = { ...state.settings, ...change }
  set({ settings })
  saving = saving
    .then(() => saveWaveformSettings(settings))
    .then(
      () => set({ error: null }),
      (e: unknown) => set({ error: String(e) }),
    )
}

/**
 * The waveform of `song`, or null until it is ready (or while the option is off). The
 * next Song's is taken in as soon as it is ready too, so it is there when it plays. Each
 * is kept under its Song's id, so one that arrives late is never shown for another.
 */
export function useWaveform(song: string | null, on: boolean): Wave | null {
  const [waves, setWaves] = useState<ReadonlyMap<string, Wave>>(new Map())
  const playing = useRef(song)

  // The playing Song's, if it is ready already.
  useEffect(() => {
    playing.current = song
    if (!on || song === null) return
    return take(song, playing, setWaves)
  }, [song, on])

  useEffect(() => {
    if (!on) return
    let gone = false
    const stops: (() => void)[] = []
    const read = (id: string) => stops.push(take(id, playing, setWaves))
    listen<string>('waveform-ready', (e) => {
      if (!gone) read(e.payload)
    }).then(
      (stop) => {
        if (gone) return stop()
        stops.push(stop)
        // It may have got ready just before anyone listened.
        if (playing.current !== null) read(playing.current)
      },
      () => {},
    )
    return () => {
      gone = true
      stops.forEach((stop) => stop())
    }
  }, [on])

  return on && song !== null ? (waves.get(song) ?? null) : null
}

/** Reads a waveform into `setWaves`, beside only the playing Song's. */
function take(
  id: string,
  playing: { current: string | null },
  setWaves: (change: (waves: ReadonlyMap<string, Wave>) => ReadonlyMap<string, Wave>) => void,
): () => void {
  let gone = false
  waveform(id).then(
    (wave) => {
      if (gone || !wave) return
      setWaves((waves) => new Map([...waves].filter(([other]) => other === playing.current)).set(id, wave))
    },
    () => {},
  )
  return () => {
    gone = true
  }
}
