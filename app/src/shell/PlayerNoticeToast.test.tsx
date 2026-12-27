import { act, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { QueueView, SongRow } from '../api'
import { skipText, usePlayer } from '../player'
import { RouterProvider } from '../router'
import { routePath, useRouter } from '../routes'
import { NOTICE_MS } from './NoticeToast'
import { PlayerNoticeToast } from './PlayerNoticeToast'
import { entry, fakePlayer, songRow } from './testing'

const { invoke, listeners } = vi.hoisted(() => ({
  invoke: vi.fn(),
  listeners: new Map<string, Set<(e: { payload: unknown }) => void>>(),
}))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, handler: (e: { payload: unknown }) => void) => {
    if (!listeners.has(name)) listeners.set(name, new Set())
    listeners.get(name)!.add(handler)
    return () => listeners.get(name)!.delete(handler)
  },
}))

function emit(name: string, payload: unknown) {
  act(() => listeners.get(name)?.forEach((h) => h({ payload })))
}

const QUEUE: QueueView = {
  entries: [entry(1), entry(2)],
  currentIndex: 0,
  repeat: 'off',
  shuffle: false,
  canUndo: false,
  status: 'playing',
  positionMs: 0,
  current: null,
}

const RAW = 'unsupported audio: unsupported feature: core (probe): no suitable format reader found'
let rows: SongRow[]

beforeEach(() => {
  listeners.clear()
  rows = [songRow('s1', 'Charlie')]
  invoke.mockReset()
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    switch (cmd) {
      case 'queue_state':
        return QUEUE
      case 'player_status':
        return { state: 'playing', path: null, positionMs: 0, durationMs: null, volume: 1, outputDevice: null }
      case 'songs_by_id':
        return rows.filter((r) => (args!.ids as string[]).includes(r.id))
      case 'queue_next':
        throw new Error('engine gone')
    }
  })
})

afterEach(() => vi.useRealTimers())

function Where() {
  return <output aria-label="route">{routePath(useRouter().route)}</output>
}

function Harness() {
  const player = usePlayer()
  return (
    <>
      <main>
        <p>The page</p>
      </main>
      <PlayerNoticeToast player={player} />
      <button type="button" onClick={() => void player.next()}>
        next
      </button>
      <Where />
    </>
  )
}

async function renderListening() {
  render(
    <RouterProvider>
      <Harness />
    </RouterProvider>,
  )
  await vi.waitFor(() => expect(listeners.get('queue-event')?.size).toBeGreaterThan(0))
}

const skipped = (reason: { type: string; message?: string }) =>
  emit('queue-event', { type: 'skipped', entry: 'e1', song: 's1', reason })

describe('Player notices', () => {
  it('say a skipped Song in plain words, naming it, with the raw error only under Details', async () => {
    await renderListening()
    skipped({ type: 'failed', message: RAW })
    const notice = await screen.findByRole('group', { name: 'Player notice' })
    expect(notice).toHaveTextContent("Couldn't play “Charlie”: this file's format isn't supported")
    expect(notice).not.toHaveTextContent(/^Skipped/)
    // Floats over the page instead of sitting in it.
    expect(notice.closest('main')).toBeNull()
    expect(screen.getByText(RAW)).not.toBeVisible()
    await userEvent.click(screen.getByText('Details'))
    expect(screen.getByText(RAW)).toBeVisible()
  })

  it('link to the Song page, and close once followed', async () => {
    await renderListening()
    skipped({ type: 'failed', message: RAW })
    await userEvent.click(await screen.findByRole('button', { name: 'Show the song' }))
    expect(screen.getByRole('status', { name: 'route' })).toHaveTextContent('/song/s1')
    expect(screen.queryByRole('group', { name: 'Player notice' })).not.toBeInTheDocument()
  })

  it('send an Unimportable Song to the Housekeeping Crate, where the reason is explained', async () => {
    rows = [songRow('s1', 'Charlie', { status: 'unimportable' })]
    await renderListening()
    skipped({ type: 'failed', message: RAW })
    await userEvent.click(await screen.findByRole('button', { name: 'Open the housekeeping crate' }))
    expect(screen.getByRole('status', { name: 'route' })).toHaveTextContent('/crate')
  })

  it('can be dismissed', async () => {
    await renderListening()
    skipped({ type: 'missing' })
    expect(await screen.findByText("Couldn't play “Charlie”: its file is missing")).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Dismiss' }))
    expect(screen.queryByRole('group', { name: 'Player notice' })).not.toBeInTheDocument()
  })

  it('go away by themselves', () => {
    const player = fakePlayer({}, { notice: { id: 1, text: "Couldn't skip" } })
    vi.useFakeTimers()
    render(
      <RouterProvider>
        <PlayerNoticeToast player={player} />
      </RouterProvider>,
    )
    expect(screen.getByText("Couldn't skip")).toBeInTheDocument()
    act(() => vi.advanceTimersByTime(NOTICE_MS - 1))
    expect(player.dismissNotice).not.toHaveBeenCalled()
    act(() => vi.advanceTimersByTime(1))
    expect(player.dismissNotice).toHaveBeenCalledTimes(1)
  })

  it('for a failed action clear once an action works again', async () => {
    await renderListening()
    await userEvent.click(screen.getByRole('button', { name: 'next' }))
    expect(await screen.findByText("Couldn't skip")).toBeInTheDocument()
    expect(screen.getByText(/engine gone/)).not.toBeVisible()
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'queue_next' || cmd === 'queue_state') return QUEUE
      if (cmd === 'player_status')
        return { state: 'playing', path: null, positionMs: 0, durationMs: null, volume: 1, outputDevice: null }
    })
    await userEvent.click(screen.getByRole('button', { name: 'next' }))
    await vi.waitFor(() => expect(screen.queryByText("Couldn't skip")).not.toBeInTheDocument())
  })
})

describe('skipText', () => {
  it('names the reason without the raw error', () => {
    expect(skipText('A', { type: 'failed', message: RAW })).toBe("Couldn't play “A”: this file's format isn't supported")
    expect(skipText('A', { type: 'failed', message: 'io error: broken pipe' })).toBe(
      "Couldn't play “A”: the file couldn't be read",
    )
    expect(skipText(null, { type: 'unfetchable', message: 'offline' })).toBe(
      "Couldn't play a song: it couldn't be downloaded",
    )
  })
})
