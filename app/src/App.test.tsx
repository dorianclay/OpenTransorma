import { fireEvent, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import App from './App'

const { invoke, open, setTheme } = vi.hoisted(() => ({
  invoke: vi.fn(),
  open: vi.fn(),
  setTheme: vi.fn(async () => {}),
}))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/plugin-dialog', () => ({ open }))
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ setTheme }) }))

const songs = [
  { path: '/music/a.flac', title: 'Alpha', artist: 'The Artists', cloudOnly: false },
  { path: '/music/b.mp3', title: 'b', artist: null, cloudOnly: true },
  { path: '/music/Live/c.ogg', title: 'Charlie', artist: 'The Artists', cloudOnly: false },
]

beforeEach(() => {
  invoke.mockReset()
  open.mockReset()
  setTheme.mockClear()
  delete document.documentElement.dataset.theme
  invoke.mockImplementation(async (cmd: string, args?: { path?: string; folder?: string }) => {
    switch (cmd) {
      case 'core_version':
        return '0.1.0'
      case 'list_songs':
        return songs.filter((s) => s.path.startsWith(`${args?.folder}/`))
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

const tabs = () => screen.getByRole('navigation', { name: 'Library' })
const playerBar = () => screen.getByRole('contentinfo', { name: 'Player' })

async function openFolder() {
  open.mockResolvedValue('/music')
  render(<App />)
  await userEvent.click(within(tabs()).getByRole('link', { name: 'Files' }))
  await userEvent.click(screen.getByRole('button', { name: 'Choose folder…' }))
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
    expect(screen.getByRole('heading', { level: 1, name: 'Housekeeping Crate' })).toBeInTheDocument()
    expect(within(tabs()).getByRole('link', { name: 'Housekeeping' })).toHaveAttribute('aria-current', 'page')

    await userEvent.click(within(tabs()).getByRole('link', { name: 'Genres' }))
    expect(screen.getByRole('heading', { level: 1, name: 'Genres' })).toBeInTheDocument()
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

  it('opens and closes both sidebars, and remembers it', async () => {
    const { unmount } = render(<App />)
    const playlists = screen.getByRole('complementary', { name: 'Playlists' })
    const queue = screen.getByRole('complementary', { name: 'Now playing and Queue' })
    const leftToggle = screen.getByRole('button', { name: 'Playlists sidebar' })
    const rightToggle = within(playerBar()).getByRole('button', { name: 'Queue' })
    expect(leftToggle).toHaveAttribute('aria-expanded', 'true')
    expect(within(queue).getByText('The Queue is empty.')).toBeVisible()

    await userEvent.click(leftToggle)
    await userEvent.click(rightToggle)
    expect(leftToggle).toHaveAttribute('aria-expanded', 'false')
    expect(rightToggle).toHaveAttribute('aria-expanded', 'false')
    expect(playlists).not.toBeVisible()
    expect(queue).not.toBeVisible()

    unmount()
    render(<App />)
    expect(screen.getByRole('button', { name: 'Playlists sidebar' })).toHaveAttribute('aria-expanded', 'false')
  })

  it('follows the OS theme by default and lets the user pin light or dark', async () => {
    render(<App />)
    const button = screen.getByRole('button', { name: 'Theme: Match system' })
    expect(document.documentElement.dataset.theme).toBeUndefined()

    await userEvent.click(button)
    expect(button).toHaveAccessibleName('Theme: Light')
    expect(document.documentElement.dataset.theme).toBe('light')
    expect(setTheme).toHaveBeenLastCalledWith('light')

    await userEvent.click(button)
    expect(document.documentElement.dataset.theme).toBe('dark')
    expect(setTheme).toHaveBeenLastCalledWith('dark')

    await userEvent.click(button)
    expect(document.documentElement.dataset.theme).toBeUndefined()
    expect(setTheme).toHaveBeenLastCalledWith(null)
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
  it('lists the Songs in a chosen folder with title, Artist and folder', async () => {
    await openFolder()

    expect(invoke).toHaveBeenCalledWith('list_songs', { folder: '/music' })
    expect(await screen.findByRole('cell', { name: 'Alpha' })).toBeInTheDocument()
    expect(screen.getAllByRole('cell', { name: 'The Artists' })).toHaveLength(2)
    expect(screen.getByRole('cell', { name: 'Live' })).toBeInTheDocument()
    expect(screen.getByText('(cloud-only)')).toBeInTheDocument()
  })

  it('keeps the listing when moving to another tab and back', async () => {
    await openFolder()
    await screen.findByRole('cell', { name: 'Alpha' })
    await userEvent.click(within(tabs()).getByRole('link', { name: 'Home' }))
    await userEvent.click(within(tabs()).getByRole('link', { name: 'Files' }))
    expect(screen.getByRole('cell', { name: 'Alpha' })).toBeInTheDocument()
    expect(invoke).toHaveBeenCalledTimes(2) // core_version + one list_songs
  })

  it('opens a folder from its name, and goes back up with the breadcrumbs or Back', async () => {
    await openFolder()
    const folders = await screen.findByRole('list', { name: 'Folders' })

    await userEvent.click(within(folders).getByRole('link', { name: 'Live' }))
    expect(invoke).toHaveBeenLastCalledWith('list_songs', { folder: '/music/Live' })
    expect(await screen.findByRole('cell', { name: 'Charlie' })).toBeInTheDocument()
    expect(screen.queryByRole('cell', { name: 'Alpha' })).not.toBeInTheDocument()
    const crumbs = screen.getByRole('navigation', { name: 'Folder' })
    expect(within(crumbs).getByText('Live')).toHaveAttribute('aria-current', 'location')

    await userEvent.click(within(crumbs).getByRole('link', { name: 'music' }))
    expect(await screen.findByRole('cell', { name: 'Alpha' })).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Back' }))
    expect(await screen.findByRole('cell', { name: 'Charlie' })).toBeInTheDocument()
  })

  it("opens an Artist's page from their name without playing the Song", async () => {
    await openFolder()
    const [artist] = await screen.findAllByRole('link', { name: 'The Artists' })

    await userEvent.click(artist)

    expect(screen.getByRole('heading', { level: 1, name: 'The Artists' })).toBeInTheDocument()
    expect(screen.getByText('Artist')).toBeInTheDocument()
    expect(within(tabs()).getByRole('link', { name: 'Artists' })).toHaveAttribute('aria-current', 'page')
    expect(invoke).not.toHaveBeenCalledWith('play', expect.anything())
  })

  it('plays a clicked Song, then pauses and resumes it', async () => {
    await openFolder()

    await userEvent.click(await screen.findByRole('cell', { name: 'Alpha' }))
    expect(invoke).toHaveBeenCalledWith('play', { path: '/music/a.flac' })
    expect(await within(playerBar()).findByText('Alpha')).toBeInTheDocument()
    expect(within(playerBar()).getByRole('link', { name: 'The Artists' })).toBeInTheDocument()
    const nowPlaying = screen.getByRole('region', { name: 'Now playing' })
    expect(within(nowPlaying).getByText('/music/a.flac')).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Pause' }))
    expect(await screen.findByRole('button', { name: 'Resume' })).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Resume' }))
    expect(await screen.findByRole('button', { name: 'Pause' })).toBeInTheDocument()
  })

  it('plays the focused Song with Enter and moves between rows with the arrow keys', async () => {
    await openFolder()
    const first = (await screen.findByRole('cell', { name: 'Alpha' })).closest<HTMLElement>('[role="row"]')!
    first.focus()

    await userEvent.keyboard('{ArrowDown}')
    await vi.waitFor(() => expect(screen.getByRole('cell', { name: /^b/ }).parentElement).toHaveFocus())
    await userEvent.keyboard('{Enter}')
    expect(invoke).toHaveBeenCalledWith('play', { path: '/music/b.mp3' })
  })

  it('shows an error when a Song cannot be played', async () => {
    const ok = invoke.getMockImplementation()!
    invoke.mockImplementation(async (cmd: string, args?: unknown) =>
      cmd === 'play' ? Promise.reject('unsupported audio') : ok(cmd, args),
    )
    await openFolder()

    await userEvent.click(await screen.findByRole('cell', { name: 'Alpha' }))

    expect(await screen.findByRole('alert')).toHaveTextContent("Couldn't play Alpha: unsupported audio")
  })
})
