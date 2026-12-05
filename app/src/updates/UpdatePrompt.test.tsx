import { act, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { CHECK_EVERY_MS, RESTART_AFTER_STOP_MS, UpdatePrompt } from './UpdatePrompt'

const { check, relaunch } = vi.hoisted(() => ({
  check: vi.fn(),
  relaunch: vi.fn(async () => {}),
}))
vi.mock('@tauri-apps/plugin-updater', () => ({ check }))
vi.mock('@tauri-apps/plugin-process', () => ({ relaunch }))

type DownloadEvent =
  | { event: 'Started'; data: { contentLength?: number } }
  | { event: 'Progress'; data: { chunkLength: number } }
  | { event: 'Finished' }

function fakeUpdate() {
  return {
    version: '0.2.0',
    download: vi.fn(async (onEvent?: (e: DownloadEvent) => void) => {
      onEvent?.({ event: 'Started', data: { contentLength: 100 } })
      onEvent?.({ event: 'Progress', data: { chunkLength: 100 } })
      onEvent?.({ event: 'Finished' })
    }),
    install: vi.fn(async () => {}),
    close: vi.fn(async () => {}),
  }
}

const prompt = () => screen.queryByRole('complementary', { name: 'App update' })

beforeEach(() => {
  check.mockReset()
  relaunch.mockClear()
  vi.spyOn(console, 'info').mockImplementation(() => {})
})

afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
})

describe('UpdatePrompt', () => {
  it('shows nothing when there is no update', async () => {
    check.mockResolvedValue(null)
    render(<UpdatePrompt playing={false} />)
    await act(async () => {})
    expect(check).toHaveBeenCalledTimes(1)
    expect(prompt()).not.toBeInTheDocument()
  })

  it('stays quiet when the check fails (offline, or a build that does not update itself)', async () => {
    check.mockRejectedValue(new Error('plugin updater not found'))
    render(<UpdatePrompt playing={false} />)
    await act(async () => {})
    expect(prompt()).not.toBeInTheDocument()
  })

  it('checks again every few hours', async () => {
    vi.useFakeTimers()
    check.mockResolvedValue(null)
    render(<UpdatePrompt playing={false} />)
    await act(async () => {})
    expect(check).toHaveBeenCalledTimes(1)

    check.mockResolvedValue(fakeUpdate())
    await act(async () => {
      vi.advanceTimersByTime(CHECK_EVERY_MS)
    })
    expect(check).toHaveBeenCalledTimes(2)
    expect(screen.getByText('Update available')).toBeInTheDocument()
  })

  it('offers the update without installing it', async () => {
    const update = fakeUpdate()
    check.mockResolvedValue(update)
    render(<UpdatePrompt playing={false} />)
    expect(await screen.findByText('Update available')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Restart to update' })).toBeInTheDocument()
    expect(update.download).not.toHaveBeenCalled()
    expect(update.install).not.toHaveBeenCalled()
    expect(relaunch).not.toHaveBeenCalled()
  })

  it('downloads, installs and relaunches when asked while nothing is playing', async () => {
    const update = fakeUpdate()
    check.mockResolvedValue(update)
    render(<UpdatePrompt playing={false} />)
    await userEvent.click(await screen.findByRole('button', { name: 'Restart to update' }))
    expect(update.download).toHaveBeenCalledTimes(1)
    expect(update.install).toHaveBeenCalledTimes(1)
    expect(relaunch).toHaveBeenCalledTimes(1)
  })

  it('shows download progress', async () => {
    const update = fakeUpdate()
    let finish = () => {}
    update.download.mockImplementation(async (onEvent?: (e: DownloadEvent) => void) => {
      onEvent?.({ event: 'Started', data: { contentLength: 200 } })
      onEvent?.({ event: 'Progress', data: { chunkLength: 50 } })
      await new Promise<void>((resolve) => (finish = resolve))
    })
    check.mockResolvedValue(update)
    render(<UpdatePrompt playing={false} />)
    await userEvent.click(await screen.findByRole('button', { name: 'Restart to update' }))
    expect(screen.getByText('Downloading update 25%')).toBeInTheDocument()
    expect(update.install).not.toHaveBeenCalled()

    await act(async () => finish())
    expect(update.install).toHaveBeenCalledTimes(1)
  })

  it('never restarts while a Song is playing: it waits for playback to stop', async () => {
    const update = fakeUpdate()
    check.mockResolvedValue(update)
    const { rerender } = render(<UpdatePrompt playing={true} />)
    await userEvent.click(await screen.findByRole('button', { name: 'Restart to update' }))
    expect(update.download).toHaveBeenCalledTimes(1)
    expect(screen.getByText('Update ready · restarts when playback stops')).toBeInTheDocument()
    expect(update.install).not.toHaveBeenCalled()
    expect(relaunch).not.toHaveBeenCalled()

    // A blip between Songs doesn't count.
    await act(async () => rerender(<UpdatePrompt playing={false} />))
    await act(async () => rerender(<UpdatePrompt playing={true} />))
    await new Promise((resolve) => setTimeout(resolve, RESTART_AFTER_STOP_MS + 100))
    expect(update.install).not.toHaveBeenCalled()

    // Paused or stopped: now it restarts.
    await act(async () => rerender(<UpdatePrompt playing={false} />))
    expect(update.install).not.toHaveBeenCalled()
    await waitFor(() => expect(relaunch).toHaveBeenCalledTimes(1), { timeout: RESTART_AFTER_STOP_MS + 1000 })
    expect(update.install).toHaveBeenCalledTimes(1)
  })

  it('can put off a waiting update until later, without downloading it again', async () => {
    const update = fakeUpdate()
    check.mockResolvedValue(update)
    const { rerender } = render(<UpdatePrompt playing={true} />)
    await userEvent.click(await screen.findByRole('button', { name: 'Restart to update' }))
    await userEvent.click(screen.getByRole('button', { name: 'Later' }))
    expect(screen.getByText('Update available')).toBeInTheDocument()

    await act(async () => rerender(<UpdatePrompt playing={false} />))
    await new Promise((resolve) => setTimeout(resolve, RESTART_AFTER_STOP_MS + 100))
    expect(update.install).not.toHaveBeenCalled()

    await userEvent.click(screen.getByRole('button', { name: 'Restart to update' }))
    expect(update.download).toHaveBeenCalledTimes(1)
    expect(update.install).toHaveBeenCalledTimes(1)
    expect(relaunch).toHaveBeenCalledTimes(1)
  })

  it('reports a failed download and lets the user try again', async () => {
    const update = fakeUpdate()
    update.download.mockRejectedValueOnce(new Error('network down'))
    check.mockResolvedValue(update)
    render(<UpdatePrompt playing={false} />)
    await userEvent.click(await screen.findByRole('button', { name: 'Restart to update' }))
    expect(screen.getByRole('alert')).toHaveTextContent("Couldn't update: Error: network down")
    expect(update.install).not.toHaveBeenCalled()

    await userEvent.click(screen.getByRole('button', { name: 'Try again' }))
    expect(update.download).toHaveBeenCalledTimes(2)
    expect(update.install).toHaveBeenCalledTimes(1)
    expect(relaunch).toHaveBeenCalledTimes(1)
  })

  it('reports a failed install without relaunching', async () => {
    const update = fakeUpdate()
    update.install.mockRejectedValueOnce(new Error('signature mismatch'))
    check.mockResolvedValue(update)
    render(<UpdatePrompt playing={false} />)
    await userEvent.click(await screen.findByRole('button', { name: 'Restart to update' }))
    expect(screen.getByRole('alert')).toHaveTextContent("Couldn't update: Error: signature mismatch")
    expect(relaunch).not.toHaveBeenCalled()
  })
})
