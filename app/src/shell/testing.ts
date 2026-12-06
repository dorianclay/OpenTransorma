// Test helpers for the player bar and the right sidebar.
import { vi } from 'vitest'
import type { QueueEntry, QueueView, SongRow } from '../api'
import type { Player } from '../player'

export function songRow(id: string, title: string | null, over: Partial<SongRow> = {}): SongRow {
  return {
    id,
    relPath: `Music/${id}.flac`,
    title,
    artist: `Artist ${id}`,
    album: null,
    durationMs: 200_000,
    status: 'present',
    cloudOnly: false,
    tagsState: 'read',
    ...over,
  }
}

export function entry(n: number, over: Partial<QueueEntry> = {}): QueueEntry {
  return { id: `e${n}`, song: `s${n}`, artist: `Artist s${n}`, origin: { type: 'user' }, ...over }
}

/** A Player whose actions are mocks; `queue` and `over` replace parts of it. */
export function fakePlayer(queue: Partial<QueueView> = {}, over: Partial<Player> = {}): Player {
  const entries = queue.entries ?? []
  const currentIndex = queue.currentIndex === undefined ? (entries.length ? 0 : null) : queue.currentIndex
  return {
    status: { state: 'stopped', path: null, positionMs: 0, durationMs: null, volume: 1, outputDevice: null },
    queue: {
      repeat: 'off',
      shuffle: false,
      canUndo: false,
      status: 'paused',
      positionMs: 0,
      current: null,
      ...queue,
      entries,
      currentIndex,
    },
    nowPlaying: queue.current ?? null,
    notice: null,
    dismissNotice: vi.fn(),
    playFolder: vi.fn(async () => {}),
    togglePause: vi.fn(async () => {}),
    next: vi.fn(async () => {}),
    previous: vi.fn(async () => {}),
    seek: vi.fn(async () => {}),
    volume: 1,
    setVolume: vi.fn(),
    setShuffle: vi.fn(async () => {}),
    setRepeat: vi.fn(async () => {}),
    jumpTo: vi.fn(async () => {}),
    remove: vi.fn(async () => {}),
    move: vi.fn(async () => {}),
    undoOffer: null,
    undo: vi.fn(async () => {}),
    dismissUndo: vi.fn(),
    ...over,
  }
}
