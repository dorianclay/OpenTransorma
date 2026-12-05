// Playback state shared by the player bar, the right sidebar and Song lists.
// Everything plays through the Queue, which lives in the Rust shell; this mirrors
// it from the `queue-event` and `player-event` events.
import { useCallback, useEffect, useState } from 'react'
import * as api from './api'
import type { PlayerStatus, QueueView, Repeat, SongRow } from './api'
import { usePersistentState } from './persist'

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
  seek: (positionMs: number) => Promise<void>
  /** 0 to 1, remembered on this device. */
  volume: number
  setVolume: (volume: number) => void
  setShuffle: (on: boolean) => Promise<void>
  setRepeat: (repeat: Repeat) => Promise<void>
  /** Plays a Queue entry, played or not. */
  jumpTo: (entry: string) => Promise<void>
  remove: (entry: string) => Promise<void>
  /** Moves an entry to `to`, its index in the Queue after the move. */
  move: (entry: string, to: number) => Promise<void>
  /**
   * Set when Play replaced the Queue and it can still be undone: a number that
   * changes with each replacement, for the "Queue replaced · Undo" toast.
   */
  undoOffer: number | null
  undo: () => Promise<void>
  dismissUndo: () => void
}

const isVolume = (v: unknown): v is number => typeof v === 'number' && v >= 0 && v <= 1

/** A Song's name for messages: its title, else its file name. */
export function songName(song: SongRow): string {
  return song.title ?? song.relPath.split('/').pop() ?? song.relPath
}

export function usePlayer(): Player {
  const [status, setStatus] = useState<PlayerStatus>(STOPPED)
  const [queue, setQueue] = useState<QueueView>(EMPTY_QUEUE)
  const [error, setError] = useState<string | null>(null)
  const [replaced, setReplaced] = useState<number | null>(null)
  const [volume, setVolumeState] = usePersistentState('opentransorma.volume', 1, isVolume)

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
        if (event.type === 'replaced') setReplaced((n) => (n ?? 0) + 1)
        refresh()
      }),
      api.on('player-event', refresh),
    ]
    return () => stops.forEach((stop) => stop())
  }, [refresh])

  // The engine starts at full volume: apply the one remembered on this device, and
  // every change after it.
  useEffect(() => {
    api.setVolume(volume).catch(() => {})
  }, [volume])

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

  const seek = useCallback(async (positionMs: number) => {
    try {
      setStatus(await api.seek(Math.round(positionMs)))
    } catch (e) {
      setError(`Couldn't seek: ${e}`)
    }
  }, [])
  const setVolume = useCallback((v: number) => setVolumeState(Math.min(1, Math.max(0, v))), [setVolumeState])
  const setShuffle = useCallback(
    (on: boolean) => act(() => api.queueSetShuffle(on), "Couldn't change shuffle"),
    [act],
  )
  const setRepeat = useCallback(
    (repeat: Repeat) => act(() => api.queueSetRepeat(repeat), "Couldn't change repeat"),
    [act],
  )
  const jumpTo = useCallback((entry: string) => act(() => api.queueJumpTo(entry), "Couldn't play that Song"), [act])
  const remove = useCallback(
    (entry: string) => act(() => api.queueRemove(entry), "Couldn't remove that Song"),
    [act],
  )
  const move = useCallback(
    (entry: string, to: number) => act(() => api.queueMove(entry, to), "Couldn't move that Song"),
    [act],
  )
  const dismissUndo = useCallback(() => setReplaced(null), [])
  const undo = useCallback(async () => {
    setReplaced(null)
    await act(api.queueUndo, "Couldn't bring the Queue back")
  }, [act])

  return {
    status,
    queue,
    nowPlaying: queue.current,
    error,
    playFolder,
    togglePause,
    next,
    previous,
    seek,
    volume,
    setVolume,
    setShuffle,
    setRepeat,
    jumpTo,
    remove,
    move,
    undoOffer: replaced !== null && queue.canUndo ? replaced : null,
    undo,
    dismissUndo,
  }
}
