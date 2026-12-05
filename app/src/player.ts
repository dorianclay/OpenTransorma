// Playback state shared by the player bar, the right sidebar and Song lists.
// Everything plays through the Queue, which lives in the Rust shell; this mirrors
// it from the `queue-event` and `player-event` events.
import { useCallback, useEffect, useState } from 'react'
import * as api from './api'
import type { PlayerStatus, QueueView, SongRow } from './api'

const STOPPED: PlayerStatus = {
  state: 'stopped',
  path: null,
  positionMs: 0,
  durationMs: null,
  volume: 1,
  outputDevice: null,
}

const EMPTY_QUEUE: QueueView = {
  entries: [],
  currentIndex: null,
  repeat: 'off',
  shuffle: false,
  canUndo: false,
  status: 'stopped',
  positionMs: 0,
  current: null,
}

export type Player = {
  status: PlayerStatus
  queue: QueueView
  /** The Queue's current Song. */
  nowPlaying: SongRow | null
  error: string | null
  /** Play: replace the Queue with every Song in `folder`, in the order shown, from `index`. */
  playFolder: (folder: string, index: number, song: SongRow) => Promise<void>
  togglePause: () => Promise<void>
  next: () => Promise<void>
  previous: () => Promise<void>
}

/** A Song's name for messages: its title, else its file name. */
export function songName(song: SongRow): string {
  return song.title ?? song.relPath.split('/').pop() ?? song.relPath
}

export function usePlayer(): Player {
  const [status, setStatus] = useState<PlayerStatus>(STOPPED)
  const [queue, setQueue] = useState<QueueView>(EMPTY_QUEUE)
  const [error, setError] = useState<string | null>(null)

  const refresh = useCallback(() => {
    api.queueState().then(setQueue, () => {})
    api.playerStatus().then(setStatus, () => {})
  }, [])

  useEffect(() => {
    refresh()
    const stops = [
      api.on('queue-event', (event) => {
        if (event.type === 'skipped') {
          setError(`Skipped a Song: ${event.reason.message ?? event.reason.type}`)
        }
        refresh()
      }),
      api.on('player-event', refresh),
    ]
    return () => stops.forEach((stop) => stop())
  }, [refresh])

  // Keep the position moving while playing.
  useEffect(() => {
    if (queue.status !== 'playing') return
    const timer = setInterval(() => {
      api.playerStatus().then(setStatus, () => {})
    }, 1000)
    return () => clearInterval(timer)
  }, [queue.status])

  const act = useCallback(
    async (call: () => Promise<QueueView>, failure: string) => {
      setError(null)
      try {
        setQueue(await call())
        setStatus(await api.playerStatus())
      } catch (e) {
        setError(`${failure}: ${e}`)
      }
    },
    [],
  )

  const playFolder = useCallback(
    (folder: string, index: number, song: SongRow) =>
      act(() => api.queuePlayFolder(folder, index), `Couldn't play ${songName(song)}`),
    [act],
  )
  const togglePause = useCallback(
    () =>
      act(queue.status === 'playing' ? api.queuePause : api.queueResume, "Couldn't change playback"),
    [act, queue.status],
  )
  const next = useCallback(() => act(api.queueNext, "Couldn't skip"), [act])
  const previous = useCallback(() => act(api.queuePrevious, "Couldn't go back"), [act])

  return { status, queue, nowPlaying: queue.current, error, playFolder, togglePause, next, previous }
}
