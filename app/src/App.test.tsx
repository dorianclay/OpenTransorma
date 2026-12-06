import { act, fireEvent, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import App from './App'
import type { LibraryStatus, QueueView, SongRow } from './api'

const { invoke, open, setTheme, listeners } = vi.hoisted(() => ({
  invoke: vi.fn(),
  open: vi.fn(),
  setTheme: vi.fn(async () => {}),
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
vi.mock('@tauri-apps/plugin-dialog', () => ({ open }))
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ setTheme }) }))

/** Sends a Tauri event to the app. */
function emit(name: string, payload: unknown) {
  act(() => listeners.get(name)?.forEach((h) => h({ payload })))
}

const row = (id: string, relPath: string, title: string | null, artist: string | null, over = {}): SongRow => ({
  id,
  relPath,
  title,
  artist,
  album: null,
  durationMs: 60_000,
  status: 'present',
  cloudOnly: false,
  tagsState: 'read',
  ...over,
})

const songs = [
  row('a', 'Live/c.ogg', 'Charlie', 'The Artists'),
  row('b', 'a.flac', 'Alpha', 'The Artists'),
  row('c', 'b.mp3', null, null, { cloudOnly: true, tagsState: 'pending' }),
]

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

let status: LibraryStatus
let queue: QueueView

/** The Songs directly in a folder, as the Files tree lists them (subfolders apart). */
const inFolder = (folder: string) =>
  songs
    .filter((s) => s.relPath.lastIndexOf('/') === (folder ? folder.length : -1) && s.relPath.startsWith(folder))
    .sort((a, b) => (a.relPath < b.relPath ? -1 : 1))

beforeEach(() => {
  invoke.mockReset()
  open.mockReset()
  listeners.clear()
  setTheme.mockClear()
  delete document.documentElement.dataset.theme
  status = OPEN
  queue = EMPTY_QUEUE
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    const folder = (args?.folder as string) ?? ''
    switch (cmd) {
      case 'core_version':
        return '0.1.0'
      case 'library_status':
        return status
      case 'folder_listing':
        return folder
          ? { rootName: 'music', count: 1, subfolders: [], files: inFolder(folder).length }
          : { rootName: 'music', count: 3, subfolders: [{ name: 'Live', songs: 1 }], files: inFolder('').length }
      case 'folder_page': {
        const offset = args!.offset as number
        return inFolder(folder).slice(offset, offset + (args!.limit as number))
      }
      case 'queue_state':
        return queue
      case 'queue_play_folder': {
        const list = inFolder(folder)
        const index = args!.index as number
        queue = {
          ...EMPTY_QUEUE,
          entries: list.map((s, i) => ({ id: `e${i}`, song: s.id, artist: s.artist, origin: { type: 'user' } })),
          currentIndex: index,
          status: 'playing',
          current: list[index],
        }
        return queue
      }
      case 'queue_pause':
        queue = { ...queue, status: 'paused' }
        return queue
      case 'queue_resume':
        queue = { ...queue, status: 'playing' }
        return queue
      case 'queue_next':
        return queue
      case 'player_status':
        return { state: 'stopped', path: null, positionMs: 0, durationMs: null, volume: 1, outputDevice: null }
      case 'search_library':
        return { songs: [], moreSongs: false, artists: { items: [], more: false }, albums: { items: [], more: false }, suggestion: null }
      case 'songs_by_id':
        return songs.filter((s) => (args!.ids as string[]).includes(s.id))
      case 'lookup_settings':
        return { enabled: false, hasDiscogsToken: false }
      case 'lookup_status':
        return { activity: 'off', queued: 0, discogsRefused: false, progress: { checked: 0, due: 0 } }
      case 'app_icon_settings':
        return { settings: { crateColour: 'blue', tile: null }, crates: [], tiles: [], platform: 'macos' }
      case 'app_icon_preview':
        return 'data:image/png;base64,'
    }
  })
})

const tabs = () => screen.getByRole('navigation', { name: 'Library' })
const playerBar = () => screen.getByRole('contentinfo', { name: 'Player' })

async function openFiles() {
  render(<App />)
  await userEvent.click(within(tabs()).getByRole('link', { name: 'Files' }))
}

describe('App shell', () => {
  it('opens on Home and shows the core version reported by the Rust core', async () => {
    render(<App />)
    expect(screen.getByRole('heading', { level: 1, name: 'Home' })).toBeInTheDocument()
    expect(within(tabs()).getByRole('link', { name: 'Home' })).toHaveAttribute('aria-current', 'page')
    expect(await screen.findByText('core 0.1.0')).toBeInTheDocument()
  })

  it('has a tab for every top-level view, Housekeeping Crate last', () => {
    render(<App />)
    const names = within(tabs())
      .getAllByRole('link')
      .map((a) => a.textContent)
    expect(names).toEqual(['Home', 'Artists', 'Albums', 'Genres', 'Styles', 'Playlists', 'Files', 'Housekeeping'])
  })

  it('switches views from the tabs', async () => {
    render(<App />)
    await userEvent.click(within(tabs()).getByRole('link', { name: 'Housekeeping' }))
    expect(screen.getByRole('heading', { level: 1, name: 'Housekeeping crate' })).toBeInTheDocument()
    expect(within(tabs()).getByRole('link', { name: 'Housekeeping' })).toHaveAttribute('aria-current', 'page')

    await userEvent.click(within(tabs()).getByRole('link', { name: 'Genres' }))
    expect(screen.getByRole('heading', { level: 1, name: 'Genres' })).toBeInTheDocument()
  })

  it('opens Settings from a gear button, in the page area like every page, as a centered column', async () => {
    render(<App />)
    const button = screen.getByRole('button', { name: 'Settings' })
    // A cog, not a sun: eight teeth (an arc on the outer circle each) and a centre hole.
    const gear = button.querySelector('svg path')!.getAttribute('d')!
    expect(gear.match(/A9\.6 9\.6/g)).toHaveLength(8)
    expect(gear).toContain('M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z')
    expect(gear).not.toMatch(/M12 2\.5v3/)

    await userEvent.click(button)
    const heading = await screen.findByRole('heading', { level: 1, name: 'Settings' })
    const column = heading.closest('section')!
    expect(column).toHaveClass('settings')
    // Straight inside the page container, which fills the space between the sidebars.
    expect(column.parentElement).toHaveClass('page')
    expect((await within(column).findAllByRole('heading', { level: 2 })).length).toBeGreaterThan(0)
  })

  it('goes back and forward with the buttons, Cmd+[ / Cmd+] and Alt+arrows', async () => {
    render(<App />)
    const back = screen.getByRole('button', { name: 'Back' })
    const forward = screen.getByRole('button', { name: 'Forward' })
    expect(back).toBeDisabled()
    expect(forward).toBeDisabled()

    await userEvent.click(within(tabs()).getByRole('link', { name: 'Albums' }))
    await userEvent.click(within(tabs()).getByRole('link', { name: 'Styles' }))

    await userEvent.click(back)
    expect(screen.getByRole('heading', { level: 1, name: 'Albums' })).toBeInTheDocument()
    expect(forward).toBeEnabled()

    fireEvent.keyDown(window, { key: '[', metaKey: true })
    expect(screen.getByRole('heading', { level: 1, name: 'Home' })).toBeInTheDocument()
    expect(back).toBeDisabled()

    fireEvent.keyDown(window, { key: 'ArrowRight', altKey: true })
    expect(screen.getByRole('heading', { level: 1, name: 'Albums' })).toBeInTheDocument()
    fireEvent.keyDown(window, { key: ']', metaKey: true })
    expect(screen.getByRole('heading', { level: 1, name: 'Styles' })).toBeInTheDocument()
    expect(forward).toBeDisabled()

    fireEvent.keyDown(window, { key: 'ArrowLeft', altKey: true })
    expect(screen.getByRole('heading', { level: 1, name: 'Albums' })).toBeInTheDocument()
  })

  it('drops forward history when navigating somewhere new', async () => {
    render(<App />)
    await userEvent.click(within(tabs()).getByRole('link', { name: 'Albums' }))
    await userEvent.click(screen.getByRole('button', { name: 'Back' }))
    await userEvent.click(within(tabs()).getByRole('link', { name: 'Artists' }))
    expect(screen.getByRole('button', { name: 'Forward' })).toBeDisabled()
  })

  it('opens and closes both sidebars from the top bar, and remembers it', async () => {
    const { unmount } = render(<App />)
    const playlists = screen.getByRole('complementary', { name: 'Playlists' })
    const right = screen.getByRole('complementary', { name: 'Details and queue' })
    const leftToggle = screen.getByRole('button', { name: 'Playlists sidebar' })
    const rightToggle = within(screen.getByRole('banner')).getByRole('button', { name: 'Details and queue sidebar' })
    expect(leftToggle).toHaveAttribute('aria-expanded', 'true')
    expect(rightToggle).toHaveAttribute('aria-expanded', 'true')
    expect(rightToggle).toHaveAttribute('title', 'Hide details and queue')
    // Details is the first tab shown.
    expect(within(right).getByRole('tab', { name: 'Details' })).toHaveAttribute('aria-selected', 'true')
    expect(within(right).getByText('Nothing playing.')).toBeVisible()

    await userEvent.click(leftToggle)
    await userEvent.click(rightToggle)
    expect(leftToggle).toHaveAttribute('aria-expanded', 'false')
    expect(rightToggle).toHaveAttribute('aria-expanded', 'false')
    expect(playlists).not.toBeVisible()
    expect(right).not.toBeVisible()

    unmount()
    render(<App />)
    expect(screen.getByRole('button', { name: 'Playlists sidebar' })).toHaveAttribute('aria-expanded', 'false')
    expect(screen.getByRole('button', { name: 'Details and queue sidebar' })).toHaveAttribute('aria-expanded', 'false')
  })

  it("opens the Queue tab from the player bar's Queue button, closes it from there, and remembers the tab", async () => {
    const { unmount } = render(<App />)
    const right = screen.getByRole('complementary', { name: 'Details and queue' })
    const queueButton = within(playerBar()).getByRole('button', { name: 'Queue' })
    const rightToggle = screen.getByRole('button', { name: 'Details and queue sidebar' })
    // Open on Details: the button isn't showing the Queue yet.
    expect(queueButton).toHaveAttribute('aria-expanded', 'false')

    await userEvent.click(queueButton)
    expect(within(right).getByRole('tab', { name: 'Queue' })).toHaveAttribute('aria-selected', 'true')
    expect(within(right).getByText('The queue is empty.')).toBeVisible()
    expect(queueButton).toHaveAttribute('aria-expanded', 'true')
    expect(queueButton).toHaveAttribute('title', 'Hide the queue')

    await userEvent.click(queueButton)
    expect(right).not.toBeVisible()
    expect(rightToggle).toHaveAttribute('aria-expanded', 'false')

    // Closed, the button opens the sidebar straight on the Queue.
    await userEvent.click(queueButton)
    expect(right).toBeVisible()
    expect(within(right).getByRole('tab', { name: 'Queue' })).toHaveAttribute('aria-selected', 'true')

    unmount()
    render(<App />)
    const again = screen.getByRole('complementary', { name: 'Details and queue' })
    expect(again).toBeVisible()
    expect(within(again).getByRole('tab', { name: 'Queue' })).toHaveAttribute('aria-selected', 'true')

    // Back on Details, the top-bar toggle closes and reopens it on Details.
    await userEvent.click(within(again).getByRole('tab', { name: 'Details' }))
    await userEvent.click(screen.getByRole('button', { name: 'Details and queue sidebar' }))
    await userEvent.click(screen.getByRole('button', { name: 'Details and queue sidebar' }))
    expect(within(again).getByRole('tab', { name: 'Details' })).toHaveAttribute('aria-selected', 'true')
  })

  it('keeps the top bar to history, search, Settings and the sidebar toggles: no app name, no theme toggle', () => {
    render(<App />)
    const bar = screen.getByRole('banner')
    expect(bar).not.toHaveTextContent('OpenTransorma')
    expect(within(bar).getAllByRole('button').map((b) => b.getAttribute('aria-label'))).toEqual([
      'Playlists sidebar',
      'Back',
      'Forward',
      'Settings',
      'Details and queue sidebar',
    ])
    // Search sits between the two button groups.
    const [start, search, end] = Array.from(bar.children)
    expect(start).toHaveClass('topbar-start')
    expect(search).toHaveRole('search')
    expect(end).toHaveClass('topbar-end')
  })

  it('sets Appearance in Settings: System by default (following the OS), or Light or Dark', async () => {
    render(<App />)
    await userEvent.click(screen.getByRole('button', { name: 'Settings' }))
    const appearance = await screen.findByRole('radiogroup', { name: 'Appearance' })
    expect(within(appearance).getByRole('radio', { name: 'System' })).toBeChecked()
    expect(document.documentElement.dataset.theme).toBeUndefined()

    await userEvent.click(within(appearance).getByRole('radio', { name: 'Light' }))
    expect(document.documentElement.dataset.theme).toBe('light')
    expect(setTheme).toHaveBeenLastCalledWith('light')

    await userEvent.click(within(appearance).getByRole('radio', { name: 'Dark' }))
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(setTheme).toHaveBeenLastCalledWith('dark')

    // System hands the page (prefers-color-scheme) and the window back to the OS.
    await userEvent.click(within(appearance).getByRole('radio', { name: 'System' }))
    expect(document.documentElement.dataset.theme).toBeUndefined()
    expect(setTheme).toHaveBeenLastCalledWith(null)
  })

  it('keeps a light or dark choice made with the old top-bar toggle', async () => {
    localStorage.setItem('opentransorma.theme', JSON.stringify('dark'))
    render(<App />)
    expect(document.documentElement.dataset.theme).toBe('dark')
    await userEvent.click(screen.getByRole('button', { name: 'Settings' }))
    expect(await screen.findByRole('radio', { name: 'Dark' })).toBeChecked()
  })

  it('shows a skipped Song as a toast over the page, not a bar in it', async () => {
    render(<App />)
    await vi.waitFor(() => expect(listeners.get('queue-event')?.size).toBeGreaterThan(0))
    emit('queue-event', {
      type: 'skipped',
      entry: 'e1',
      song: 'a',
      reason: { type: 'failed', message: 'unsupported audio: no suitable format reader found' },
    })
    const notice = await screen.findByRole('group', { name: 'Player notice' })
    expect(notice).toHaveTextContent("Couldn't play “Charlie”: this file's format isn't supported")
    expect(notice.closest('main')).toBeNull()
    expect(notice.closest('.toasts')).not.toBeNull()
  })

  it('focuses search with / and shows the results page on Enter', async () => {
    render(<App />)
    await userEvent.keyboard('/')
    const search = screen.getByRole('searchbox', { name: 'Search' })
    expect(search).toHaveFocus()

    await userEvent.type(search, 'daft punk{Enter}')
    expect(screen.getByRole('heading', { level: 1, name: 'Results for “daft punk”' })).toBeInTheDocument()
  })
})

describe('Files', () => {
  it('shows the root folder collapsed, and its Songs with title, Artist, time and file once expanded', async () => {
    await openFiles()
    const root = await screen.findByRole('row', { name: 'music 3 songs' })
    expect(root).toHaveAttribute('aria-expanded', 'false')
    expect(screen.queryByRole('gridcell', { name: 'Alpha' })).not.toBeInTheDocument()

    await userEvent.click(root)
    expect(await screen.findByRole('gridcell', { name: 'Alpha' })).toBeInTheDocument()
    expect(screen.getByRole('row', { name: 'Live 1 song' })).toHaveAttribute('aria-expanded', 'false')
    expect(screen.getAllByRole('gridcell', { name: 'The Artists' })).toHaveLength(1)
    expect(screen.getByRole('gridcell', { name: 'a.flac' })).toBeInTheDocument()
    // A Song whose Tags aren't read yet shows its file name.
    expect(screen.getAllByRole('gridcell', { name: /^b\.mp3/ })).toHaveLength(2)
    expect(screen.getByText('Cloud-only')).toHaveClass('badge')
    expect(screen.getAllByRole('gridcell', { name: '1:00' })).toHaveLength(2)

    await userEvent.click(screen.getByRole('row', { name: 'Live 1 song' }))
    expect(await screen.findByRole('gridcell', { name: 'Charlie' })).toBeInTheDocument()
    expect(invoke).toHaveBeenCalledWith('folder_listing', { folder: 'Live' })
  })

  it('asks for a Root Folder when there is no Library, and opens the chosen one', async () => {
    status = { state: 'noLibrary' }
    open.mockResolvedValue('/new/music')
    await openFiles()
    expect(await screen.findByText(/Choose the root folder where your music lives/)).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Choose root folder…' }))

    expect(invoke).toHaveBeenCalledWith('open_library_folder', { path: '/new/music' })
  })

  it('plays a double-clicked Song through the Queue, replacing it with the Songs of its folder', async () => {
    localStorage.setItem('files.expanded', JSON.stringify({ 'lib-1': [''] }))
    await openFiles()

    await userEvent.dblClick(await screen.findByRole('gridcell', { name: 'Alpha' }))

    expect(invoke).toHaveBeenCalledWith('queue_play_folder', { folder: '', index: 0 })
    expect(await within(playerBar()).findByText('Alpha')).toBeInTheDocument()
    const sidebar = screen.getByRole('complementary', { name: 'Details and queue' })
    expect(within(sidebar).getByRole('tab', { name: 'Queue: 2 songs' })).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Pause' }))
    expect(invoke).toHaveBeenCalledWith('queue_pause')
    await userEvent.click(await screen.findByRole('button', { name: 'Resume' }))
    expect(await screen.findByRole('button', { name: 'Pause' })).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Next' }))
    expect(invoke).toHaveBeenCalledWith('queue_next')
  })

  it("opens an Artist's page from their name without playing the Song", async () => {
    localStorage.setItem('files.expanded', JSON.stringify({ 'lib-1': [''] }))
    await openFiles()
    const [artist] = await screen.findAllByRole('link', { name: 'The Artists' })

    await userEvent.click(artist)

    expect(screen.getByRole('heading', { level: 1, name: 'The Artists' })).toBeInTheDocument()
    expect(invoke).not.toHaveBeenCalledWith('queue_play_folder', expect.anything())
  })

  it('reads the tree again as Songs arrive', async () => {
    await openFiles()
    await screen.findByRole('row', { name: 'music 3 songs' })
    const listings = () => invoke.mock.calls.filter(([c]) => c === 'folder_listing').length
    const before = listings()

    emit('songs-changed', null)

    await vi.waitFor(() => expect(listings()).toBe(before + 1), { timeout: 3000 })
  })

  it('shows tag-reading progress', async () => {
    await openFiles()
    const progress = { total: 10, done: 4, read: 4, unimportable: 0, deferred: 0, failed: 0, cloudOnly: 0 }
    emit('library-status', { ...OPEN, activity: { kind: 'readingTags', progress } })
    emit('tag-progress', progress)

    expect(await screen.findByRole('progressbar', { name: 'Reading tags' })).toHaveAttribute('value', '4')
    expect(screen.getByText('Reading tags: 4 of 10')).toBeInTheDocument()
  })

  it('asks what to do when another device holds the lease', async () => {
    render(<App />)
    await vi.waitFor(() => expect(listeners.get('library-status')?.size).toBeGreaterThan(0))
    emit('library-status', {
      state: 'leaseHeld',
      rootFolder: '/music',
      deviceName: 'Studio iMac',
      heartbeatAt: 0,
      probablyStale: false,
      waiting: false,
    })

    const dialog = await screen.findByRole('dialog')
    expect(dialog).toHaveTextContent('Studio iMac')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Take over' }))
    expect(invoke).toHaveBeenCalledWith('answer_lease', { choice: 'takeOver' })
  })
})
