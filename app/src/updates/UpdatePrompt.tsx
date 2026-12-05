// The quiet "Update available · Restart to update" prompt (docs/spec/packaging.md).
// It checks GitHub Releases at startup and every few hours, never installs on its
// own, and never restarts the app while a Song is playing: if the user asks to
// update mid-Song, it downloads, then waits for playback to pause or stop.
import { relaunch } from '@tauri-apps/plugin-process'
import { check } from '@tauri-apps/plugin-updater'
import type { Update } from '@tauri-apps/plugin-updater'
import { useCallback, useEffect, useRef, useState } from 'react'
import './UpdatePrompt.css'

export const CHECK_EVERY_MS = 6 * 60 * 60 * 1000
const CHECK_TIMEOUT_MS = 30_000
export const RESTART_AFTER_STOP_MS = 1500

export type UpdateState =
  | { step: 'idle' }
  | { step: 'available'; version: string }
  | { step: 'downloading'; version: string; percent: number | null }
  | { step: 'waiting'; version: string }
  | { step: 'installing'; version: string }
  | { step: 'error'; version: string; message: string }

export function UpdatePrompt({ playing }: { playing: boolean }) {
  const [state, setState] = useState<UpdateState>({ step: 'idle' })
  const update = useRef<Update | null>(null)
  const downloaded = useRef(false)
  // Read inside async steps, which outlive the render that started them.
  const playingNow = useRef(playing)
  useEffect(() => {
    playingNow.current = playing
  }, [playing])

  // Look for an update now and every few hours, until one is found.
  useEffect(() => {
    let cancelled = false
    async function look() {
      if (update.current) return
      try {
        const found = await check({ timeout: CHECK_TIMEOUT_MS })
        if (cancelled || !found) return
        update.current = found
        setState({ step: 'available', version: found.version })
      } catch (e) {
        // Offline, GitHub unreachable, or a build that doesn't update itself
        // (.deb/.rpm, development): stay quiet.
        console.info('Update check skipped:', e)
      }
    }
    void look()
    const timer = setInterval(() => void look(), CHECK_EVERY_MS)
    return () => {
      cancelled = true
      clearInterval(timer)
    }
  }, [])

  const install = useCallback(async (version: string) => {
    const found = update.current
    if (!found) return
    setState({ step: 'installing', version })
    try {
      // On Windows the installer takes over and closes the app here.
      await found.install()
      await relaunch()
    } catch (e) {
      setState({ step: 'error', version, message: String(e) })
    }
  }, [])

  const start = useCallback(async () => {
    const found = update.current
    if (!found) return
    const version = found.version
    try {
      if (!downloaded.current) {
        let total: number | undefined
        let received = 0
        setState({ step: 'downloading', version, percent: null })
        await found.download((event) => {
          if (event.event === 'Started') total = event.data.contentLength
          if (event.event === 'Progress') {
            received += event.data.chunkLength
            if (total) setState({ step: 'downloading', version, percent: Math.min(100, Math.round((received / total) * 100)) })
          }
        })
        downloaded.current = true
      }
    } catch (e) {
      setState({ step: 'error', version, message: String(e) })
      return
    }
    if (playingNow.current) setState({ step: 'waiting', version })
    else await install(version)
  }, [install])

  // Waiting for the Song to pause or stop, then restart once playback has stayed
  // still for a moment (not in the gap between one Song and the next).
  useEffect(() => {
    if (state.step !== 'waiting' || playing) return
    const timer = setTimeout(() => void install(state.version), RESTART_AFTER_STOP_MS)
    return () => clearTimeout(timer)
  }, [state, playing, install])

  const later = () => {
    if (state.step === 'idle') return
    setState({ step: 'available', version: state.version })
  }

  if (state.step === 'idle') return null
  return (
    <aside className="update-prompt" aria-label="App update" aria-live="polite">
      <UpdateBody state={state} onUpdate={start} onLater={later} />
    </aside>
  )
}

function UpdateBody({
  state,
  onUpdate,
  onLater,
}: {
  state: Exclude<UpdateState, { step: 'idle' }>
  onUpdate: () => void
  onLater: () => void
}) {
  switch (state.step) {
    case 'available':
      return (
        <>
          <span title={`OpenTransorma ${state.version}`}>Update available</span>
          <span aria-hidden="true">·</span>
          <button type="button" className="update-action" onClick={onUpdate}>
            Restart to update
          </button>
        </>
      )
    case 'downloading':
      return <span>Downloading update{state.percent === null ? '…' : ` ${state.percent}%`}</span>
    case 'waiting':
      return (
        <>
          <span>Update ready · restarts when playback stops</span>
          <button type="button" className="update-action" onClick={onLater}>
            Later
          </button>
        </>
      )
    case 'installing':
      return <span>Installing update…</span>
    case 'error':
      return (
        <>
          <span role="alert" className="update-error" title={state.message}>
            Couldn't update: {state.message}
          </span>
          <button type="button" className="update-action" onClick={onUpdate}>
            Try again
          </button>
        </>
      )
  }
}
