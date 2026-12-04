import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import App from './App'

const { invoke, open } = vi.hoisted(() => ({ invoke: vi.fn(), open: vi.fn() }))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/plugin-dialog', () => ({ open }))

const songs = [
  { path: '/music/a.flac', title: 'Alpha', artist: 'The Artists', cloudOnly: false },
  { path: '/music/b.mp3', title: 'b', artist: null, cloudOnly: true },
]

beforeEach(() => {
  invoke.mockReset()
  open.mockReset()
  invoke.mockImplementation(async (cmd: string, args?: { path?: string }) => {
    switch (cmd) {
      case 'core_version':
        return '0.1.0'
      case 'list_songs':
        return songs
      case 'play':
        return { state: 'playing', path: args?.path }
      case 'pause':
        return { state: 'paused', path: '/music/a.flac' }
      case 'resume':
      case 'player_status':
        return { state: 'playing', path: '/music/a.flac' }
    }
  })
})

describe('App', () => {
  it('shows the core version reported by the Rust core', async () => {
    render(<App />)
    expect(screen.getByRole('heading', { name: 'OpenTransorma' })).toBeInTheDocument()
    expect(await screen.findByText('core 0.1.0')).toBeInTheDocument()
  })

  it('lists the songs in a chosen folder with title and artist', async () => {
    open.mockResolvedValue('/music')
    render(<App />)

    await userEvent.click(screen.getByRole('button', { name: 'Choose folder…' }))

    expect(invoke).toHaveBeenCalledWith('list_songs', { folder: '/music' })
    expect(await screen.findByRole('cell', { name: 'Alpha' })).toBeInTheDocument()
    expect(screen.getByRole('cell', { name: 'The Artists' })).toBeInTheDocument()
    expect(screen.getByText('(cloud-only)')).toBeInTheDocument()
  })

  it('plays a clicked song, then pauses and resumes it', async () => {
    open.mockResolvedValue('/music')
    render(<App />)
    await userEvent.click(screen.getByRole('button', { name: 'Choose folder…' }))

    await userEvent.click(await screen.findByRole('cell', { name: 'Alpha' }))
    expect(invoke).toHaveBeenCalledWith('play', { path: '/music/a.flac' })
    expect(await screen.findByText('Alpha · The Artists')).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Pause' }))
    expect(await screen.findByRole('button', { name: 'Resume' })).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Resume' }))
    expect(await screen.findByRole('button', { name: 'Pause' })).toBeInTheDocument()
  })

  it('shows an error when a song cannot be played', async () => {
    open.mockResolvedValue('/music')
    const ok = invoke.getMockImplementation()!
    invoke.mockImplementation(async (cmd: string, args?: unknown) =>
      cmd === 'play' ? Promise.reject('unsupported audio') : ok(cmd, args),
    )
    render(<App />)
    await userEvent.click(screen.getByRole('button', { name: 'Choose folder…' }))

    await userEvent.click(await screen.findByRole('cell', { name: 'Alpha' }))

    expect(await screen.findByRole('alert')).toHaveTextContent("Couldn't play Alpha: unsupported audio")
  })
})
