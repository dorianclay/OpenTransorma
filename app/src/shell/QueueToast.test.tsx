import { act, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { QueueView } from '../api'
import { usePlayer } from '../player'
import { QueueToast, TOAST_MS } from './QueueToast'
import { entry, fakePlayer } from './testing'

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
  canUndo: true,
  status: 'playing',
  positionMs: 0,
  current: null,
}

let queue: QueueView

beforeEach(() => {
  listeners.clear()
  queue = QUEUE
  invoke.mockReset()
  invoke.mockImplementation(async (cmd: string) => {
    switch (cmd) {
      case 'queue_state':
        return queue
      case 'queue_undo':
        queue = { ...queue, canUndo: false }
        return queue
      case 'player_status':
        return { state: 'playing', path: null, positionMs: 0, durationMs: null, volume: 1, outputDevice: null }
    }
  })
})

afterEach(() => vi.useRealTimers())

function Harness() {
  return <QueueToast player={usePlayer()} />
}

async function renderListening() {
  render(<Harness />)
  await vi.waitFor(() => expect(listeners.get('queue-event')?.size).toBeGreaterThan(0))
}

describe('Queue replaced · Undo', () => {
  it('is offered when Play replaces the Queue, and Undo brings the old one back', async () => {
    await renderListening()
    expect(screen.queryByText('Queue replaced')).not.toBeInTheDocument()

    emit('queue-event', { type: 'replaced' })
    expect(await screen.findByText('Queue replaced')).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Undo' }))
    expect(invoke).toHaveBeenCalledWith('queue_undo')
    expect(screen.queryByText('Queue replaced')).not.toBeInTheDocument()
  })

  it('is not offered when there is nothing to undo, and goes once the Queue is edited', async () => {
    queue = { ...QUEUE, canUndo: false }
    await renderListening()
    emit('queue-event', { type: 'replaced' })
    await vi.waitFor(() => expect(invoke.mock.calls.filter(([c]) => c === 'queue_state').length).toBe(2))
    expect(screen.queryByText('Queue replaced')).not.toBeInTheDocument()

    queue = QUEUE
    emit('queue-event', { type: 'replaced' })
    expect(await screen.findByText('Queue replaced')).toBeInTheDocument()
    // Play next, Add to Queue, moving or removing clears the undo in the core.
    queue = { ...QUEUE, canUndo: false }
    emit('queue-event', { type: 'changed' })
    await vi.waitFor(() => expect(screen.queryByText('Queue replaced')).not.toBeInTheDocument())
  })

  it('can be dismissed, and goes away by itself', async () => {
    const player = fakePlayer({}, { undoOffer: 1 })
    vi.useFakeTimers()
    render(<QueueToast player={player} />)
    expect(screen.getByRole('status')).toHaveTextContent('Queue replaced')

    act(() => vi.advanceTimersByTime(TOAST_MS - 1))
    expect(player.dismissUndo).not.toHaveBeenCalled()
    act(() => vi.advanceTimersByTime(1))
    expect(player.dismissUndo).toHaveBeenCalledTimes(1)

    act(() => screen.getByRole('button', { name: 'Dismiss' }).click())
    expect(player.dismissUndo).toHaveBeenCalledTimes(2)
  })
})

describe('Volume', () => {
  function VolumeHarness() {
    const player = usePlayer()
    return (
      <>
        <output aria-label="volume">{player.volume}</output>
        <button type="button" onClick={() => player.setVolume(0.25)}>
          quieter
        </button>
      </>
    )
  }

  it("starts at the engine's volume, which the app applied from this device's settings", async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'queue_state') return queue
      if (cmd === 'player_status')
        return { state: 'stopped', path: null, positionMs: 0, durationMs: null, volume: 0.4, outputDevice: null }
    })
    render(<VolumeHarness />)
    expect(await screen.findByText('0.4')).toBeInTheDocument()
    expect(invoke).not.toHaveBeenCalledWith('set_volume', expect.anything())
  })

  it('applies a change at once and saves it once it settles', async () => {
    render(<VolumeHarness />)
    await screen.findByText('1')
    vi.useFakeTimers()
    act(() => screen.getByRole('button', { name: 'quieter' }).click())
    expect(invoke).toHaveBeenCalledWith('set_volume', { volume: 0.25 })
    expect(invoke).not.toHaveBeenCalledWith('save_volume', expect.anything())
    act(() => vi.advanceTimersByTime(500))
    expect(invoke).toHaveBeenCalledWith('save_volume', { volume: 0.25 })
  })
})
