// Playback state shared by the player bar, the right sidebar and Song lists.
import { useCallback, useEffect, useState } from 'react'
import * as api from './api'
import type { PlayerStatus, SongEntry } from './api'

const STOPPED: PlayerStatus = {
  state: 'stopped',
  path: null,
  positionMs: 0,
  durationMs: null,
  volume: 1,
  outputDevice: null,
}

export type Player = {
  status: PlayerStatus
  /** The Song last started from the app, while it is still the one loaded. */
  nowPlaying: SongEntry | null
  error: string | null
  play: (song: SongEntry) => Promise<void>
  togglePause: () => Promise<void>
}

export function usePlayer(): Player {
  const [status, setStatus] = useState<PlayerStatus>(STOPPED)
  const [started, setStarted] = useState<SongEntry | null>(null)
  const [error, setError] = useState<string | null>(null)

  // Notice when a Song finishes on its own.
  useEffect(() => {
    if (status.state !== 'playing') return
    const timer = setInterval(() => {
      api.playerStatus().then(setStatus, () => {})
    }, 1000)
    return () => clearInterval(timer)
  }, [status.state])

  const play = useCallback(async (song: SongEntry) => {
    setError(null)
    try {
      setStatus(await api.play(song.path))
      setStarted(song)
    } catch (e) {
      setError(`Couldn't play ${song.title}: ${e}`)
    }
  }, [])

  const togglePause = useCallback(async () => {
    setStatus(await (status.state === 'paused' ? api.resume() : api.pause()))
  }, [status.state])

  const nowPlaying = started && started.path === status.path ? started : null
  return { status, nowPlaying, error, play, togglePause }
}
