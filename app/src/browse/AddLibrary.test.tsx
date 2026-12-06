import { render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import App from '../App'
import type { LibraryStatus, QueueView } from '../api'
import type { Home } from './api'

const { invoke, open } = vi.hoisted(() => ({ invoke: vi.fn(), open: vi.fn() }))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => {} }))
vi.mock('@tauri-apps/plugin-dialog', () => ({ open }))
vi.mock('@tauri-apps/plugin-updater', () => ({ check: async () => null }))
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ setTheme: async () => {} }) }))

const OPEN: LibraryStatus = {
  state: 'open',
  libraryId: 'lib-1',
  rootFolder: '/music',
  readOnly: null,
  divergence: null,
  activity: { kind: 'idle' },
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
const EMPTY_HOME: Home = { recentlyAdded: [], recentlyPlayed: [], genres: [] }
const tile = { name: 'Ace', key: 'alpha\u001face', albumArtist: 'Alpha', year: 2001, songs: 2, cover: null }

let status: LibraryStatus
let home: Home | null
let songs: number

beforeEach(() => {
  invoke.mockReset()
  open.mockReset()
  status = { state: 'noLibrary' }
  home = null
  songs = 0
  invoke.mockImplementation(async (cmd: string) => {
    switch (cmd) {
      case 'core_version':
        return '0.1.0'
      case 'library_status':
        return status
      case 'queue_state':
        return EMPTY_QUEUE
      case 'player_status':
        return { state: 'stopped', path: null, positionMs: 0, durationMs: null, volume: 1, outputDevice: null }
      case 'playlist_tree':
        return []
      case 'browse_home':
        if (!home) throw 'no library is open'
        return home
      case 'folder_listing':
        if (status.state !== 'open') throw 'no library is open'
        return { rootName: 'music', count: songs, subfolders: [], files: songs }
      case 'folder_page':
        return []
      case 'open_library_folder':
        return null
    }
  })
})

const tabs = () => screen.getByRole('navigation', { name: 'Library' })

describe('Home with nothing to browse', () => {
  it('with no Library, offers Choose Root Folder…, which opens the chooser and then Files', async () => {
    open.mockResolvedValue('/Users/me/Music')
    render(<App />)
    expect(await screen.findByRole('heading', { name: 'Add your music' })).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Choose root folder…' }))
    expect(open).toHaveBeenCalledWith(expect.objectContaining({ directory: true }))
    expect(invoke).toHaveBeenCalledWith('open_library_folder', { path: '/Users/me/Music' })
    expect(await screen.findByRole('heading', { level: 1, name: 'Files' })).toBeInTheDocument()
    expect(within(tabs()).getByRole('link', { name: 'Files' })).toHaveAttribute('aria-current', 'page')
  })

  it('stays on Home when the chooser is cancelled', async () => {
    open.mockResolvedValue(null)
    render(<App />)
    await userEvent.click(await screen.findByRole('button', { name: 'Choose root folder…' }))
    expect(invoke).not.toHaveBeenCalledWith('open_library_folder', expect.anything())
    expect(screen.getByRole('heading', { level: 1, name: 'Home' })).toBeInTheDocument()
  })

  it('with an open Library that has no Songs, offers to choose another Root Folder', async () => {
    status = OPEN
    home = EMPTY_HOME
    open.mockResolvedValue('/Volumes/Music')
    render(<App />)
    expect(await screen.findByText(/No songs were found in \/music/)).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Change root folder…' }))
    expect(invoke).toHaveBeenCalledWith('open_library_folder', { path: '/Volumes/Music' })
  })

  it('steps aside once the Library has Songs, even before their Tags are read', async () => {
    status = OPEN
    home = EMPTY_HOME
    songs = 3
    render(<App />)
    expect(await screen.findByText(/Nothing to browse yet/)).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: /Root Folder/ })).toBeNull()
  })

  it('is not shown when there is something to browse', async () => {
    status = OPEN
    home = { ...EMPTY_HOME, recentlyAdded: [tile] }
    songs = 2
    render(<App />)
    expect(await screen.findByRole('region', { name: 'Recently added' })).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: /Root Folder/ })).toBeNull()
    expect(screen.queryByText(/Nothing to browse yet/)).toBeNull()
  })
})
