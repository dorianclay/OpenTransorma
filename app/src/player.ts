// Playback state shared by the player bar, the right sidebar and Song lists.
// Everything plays through the Queue, which lives in the Rust shell; this mirrors
// it from the `queue-event` and `player-event` events.
import { useCallback, useEffect, useRef, useState } from 'react'
import * as api from './api'
import { useSongsChanged } from './songsChanged'
import type { PlayerStatus, QueueView, Repeat, SongRow } from './api'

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
  /** Something to tell the user (a Song skipped, an action that failed), shown as a toast. */
  notice: PlayerNotice | null
  dismissNotice: () => void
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

/**
 * A player notice, in plain words. `link` says where it can be looked into or fixed; the
 * raw error, if any, goes in `detail`, shown only under "Details".
 */
export type PlayerNotice = {
  /** Changes with every notice, so each one starts its own clock. */
  id: number
  text: string
  link?: { to: 'song'; id: string } | { to: 'crate' }
  detail?: string
  /** An action failed: cleared by the next one that works. */
  action?: boolean
}

type SkipReason = Extract<api.QueueEvent, { type: 'skipped' }>['reason']

/** Why a Song was skipped, in plain words. */
export function skipText(name: string | null, reason: SkipReason): string {
  const song = name ? `“${name}”` : 'a song'
  const message = reason.message ?? ''
  switch (reason.type) {
    case 'missing':
      return `Couldn't play ${song}: its file is missing`
    case 'unfetchable':
      return `Couldn't play ${song}: it couldn't be downloaded`
    default:
      return /unsupported|no suitable format reader/i.test(message)
        ? `Couldn't play ${song}: this file's format isn't supported`
        : `Couldn't play ${song}: the file couldn't be read`
  }
}

/** A Song's name for messages: its title, else its file name. */
export function songName(song: SongRow): string {
  return song.title ?? song.relPath.split('/').pop() ?? song.relPath
}

/**
 * The current Song's length and position. Seeking needs a Song loaded in the player, so a
 * Queue reopened paused can't seek until it resumes.
 */
export function playbackOf({ status, queue, nowPlaying }: Player) {
  const loaded = status.state !== 'stopped' && status.path !== null
  const duration = (loaded ? status.durationMs : null) ?? nowPlaying?.durationMs ?? null
  const position = loaded ? status.positionMs : queue.positionMs
  return { duration, position, canSeek: loaded && duration !== null && duration > 0 }
}

export function usePlayer(): Player {
  const [status, setStatus] = useState<PlayerStatus>(STOPPED)
  const [queue, setQueue] = useState<QueueView>(EMPTY_QUEUE)
  const [notice, setNotice] = useState<PlayerNotice | null>(null)
  const noticeCount = useRef(0)
  const tell = useCallback((n: Omit<PlayerNotice, 'id'>) => setNotice({ ...n, id: ++noticeCount.current }), [])
  const dismissNotice = useCallback(() => setNotice(null), [])
  const [replaced, setReplaced] = useState<number | null>(null)
  const [volume, setVolumeState] = useState(1)
  // The engine starts at this device's saved volume; take it from the first status.
  const volumeLoaded = useRef(false)
  const appliedVolume = useRef(1)

  const refresh = useCallback(() => {
    api.queueState().then(setQueue, () => {})
    api.playerStatus().then((s) => {
      setStatus(s)
      if (!volumeLoaded.current) {
        volumeLoaded.current = true
        appliedVolume.current = s.volume
        setVolumeState(s.volume)
      }
    }, () => {})
  }, [])

  useEffect(() => {
    refresh()
    const stops = [
      api.on('queue-event', (event) => {
        if (event.type === 'skipped') {
          const { song, reason } = event
          // Name the Song; Unimportable ones are explained in the Housekeeping Crate.
          const say = (row: SongRow | undefined) =>
            tell({
              text: skipText(row ? songName(row) : null, reason),
              link: row?.status === 'unimportable' || reason.type === 'missing' ? { to: 'crate' } : { to: 'song', id: song },
              detail: reason.message,
            })
          api.songsById([song]).then((rows) => say(rows[0]), () => say(undefined))
        }
        if (event.type === 'replaced') setReplaced((n) => (n ?? 0) + 1)
        refresh()
      }),
      api.on('player-event', refresh),
    ]
    return () => stops.forEach((stop) => stop())
  }, [refresh, tell])
  // The current Song's row (its title, Artist…) as the Library has it now.
  useSongsChanged(refresh)

  // Apply each change of volume at once, and save it on this device once it settles.
  useEffect(() => {
    if (!volumeLoaded.current || volume === appliedVolume.current) return
    appliedVolume.current = volume
    api.setVolume(volume).catch(() => {})
    const save = setTimeout(() => api.saveVolume(volume).catch(() => {}), 500)
    return () => clearTimeout(save)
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
      try {
        setQueue(await call())
        setNotice((n) => (n?.action ? null : n))
        setStatus(await api.playerStatus())
      } catch (e) {
        tell({ text: failure, detail: String(e), action: true })
      }
    },
    [tell],
  )

  const playFolder = useCallback(
    (folder: string, index: number, song: SongRow) =>
      act(() => api.queuePlayFolder(folder, index), `Couldn't play “${songName(song)}”`),
    [act],
  )
  const togglePause = useCallback(
    () =>
      act(queue.status === 'playing' ? api.queuePause : api.queueResume, "Couldn't change playback"),
    [act, queue.status],
  )
  const next = useCallback(() => act(api.queueNext, "Couldn't skip"), [act])
  const previous = useCallback(() => act(api.queuePrevious, "Couldn't go back"), [act])

  const seek = useCallback(
    async (positionMs: number) => {
      try {
        setStatus(await api.seek(Math.round(positionMs)))
      } catch (e) {
        tell({ text: "Couldn't move to that point in the song", detail: String(e), action: true })
      }
    },
    [tell],
  )
  const setVolume = useCallback((v: number) => setVolumeState(Math.min(1, Math.max(0, v))), [setVolumeState])
  const setShuffle = useCallback(
    (on: boolean) => act(() => api.queueSetShuffle(on), "Couldn't change shuffle"),
    [act],
  )
  const setRepeat = useCallback(
    (repeat: Repeat) => act(() => api.queueSetRepeat(repeat), "Couldn't change repeat"),
    [act],
  )
  const jumpTo = useCallback((entry: string) => act(() => api.queueJumpTo(entry), "Couldn't play that song"), [act])
  const remove = useCallback(
    (entry: string) => act(() => api.queueRemove(entry), "Couldn't remove that song"),
    [act],
  )
  const move = useCallback(
    (entry: string, to: number) => act(() => api.queueMove(entry, to), "Couldn't move that song"),
    [act],
  )
  const dismissUndo = useCallback(() => setReplaced(null), [])
  const undo = useCallback(async () => {
    setReplaced(null)
    await act(api.queueUndo, "Couldn't bring the queue back")
  }, [act])

  return {
    status,
    queue,
    nowPlaying: queue.current,
    notice,
    dismissNotice,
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
