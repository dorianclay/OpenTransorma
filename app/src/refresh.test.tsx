// After a tag save (and Undo, Retry write, Pick the spelling), every open view showing
// the edited Songs updates at once (#96): Song tables, Browse grids and pages, Search
// results, the now-playing panel and the Queue, and artwork already on screen.
import { act, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import App from './App'
import type { Library } from './library'
import type { LibraryStatus, QueueView, SongDetails, SongRow, SongsChanged } from './api'
import type { AlbumView, Home, Tile } from './browse/api'
import { useCoverChanges } from './browse/artwork'
import { usePlayer } from './player'
import { RouterProvider } from './router'
import type { SearchView } from './search/api'
import { SearchPage } from './search/SearchPage'
import { NowPlayingSidebar } from './shell/NowPlaying'
import { onSongsChanged, REFRESH_MS } from './songsChanged'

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
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }))
vi.mock('@tauri-apps/plugin-updater', () => ({ check: async () => null }))
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ setTheme: async () => {} }) }))

/** What a save sends: these Songs written, these covers changed. */
function saved(songs: string[], covers: string[] = []) {
  const changed: SongsChanged = { songs, covers }
  act(() => listeners.get('songs-changed')?.forEach((h) => h({ payload: changed })))
}

/** Well under the old one-second wait: "at once". */
const AT_ONCE = { timeout: 300 }

const row = (id: string, title: string, over: Partial<SongRow> = {}): SongRow => ({
  id,
  relPath: `Alpha/${id}.flac`,
  title,
  artist: 'Alpha',
  album: null,
  durationMs: 60_000,
  status: 'present',
  cloudOnly: false,
  tagsState: 'read',
  ...over,
})
const album = (name: string, cover: string): Tile => ({
  name,
  key: `alpha\u001f${name.toLowerCase()}`,
  albumArtist: 'Alpha',
  year: 2001,
  songs: 2,
  cover,
})

const OPEN: LibraryStatus = {
  state: 'open',
  libraryId: 'lib-1',
  rootFolder: '/music',
  readOnly: null,
  divergence: null,
  activity: { kind: 'idle' },
}
const STOPPED: QueueView = {
  entries: [],
  currentIndex: null,
  repeat: 'off',
  shuffle: false,
  canUndo: false,
  status: 'stopped',
  positionMs: 0,
  current: null,
}

/** The Library as the commands answer now; a test edits it, then sends `saved`. */
let titles: Record<string, string>
let artists: Tile[]
let queue: QueueView
let urls: number
const createObjectURL = vi.fn(() => `blob:${++urls}`)
const revokeObjectURL = vi.fn()

const songsOf = (ids: string[]) => ids.map((id) => row(id, titles[id]))
const ace = (): AlbumView => ({
  key: 'alpha\u001face',
  title: 'Ace',
  albumArtist: 'Alpha',
  isCompilation: false,
  year: 2001,
  durationMs: 120_000,
  cover: 'a1',
  songs: songsOf(['a1', 'a2']),
})
const details = (id: string): SongDetails => ({
  song: row(id, titles[id]),
  artists: ['Alpha'],
  album: null,
  genres: [],
  styles: [],
  tags: [{ field: 'TITLE', values: [titles[id]] }],
})

beforeEach(() => {
  urls = 0
  titles = { a1: 'First', a2: 'Second', s1: 'Von dutch', s2: 'Apple' }
  artists = [{ ...album('Alpha', 'unused'), key: 'alpha', albumArtist: null, cover: null }]
  queue = STOPPED
  listeners.clear()
  invoke.mockReset()
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    switch (cmd) {
      case 'library_status':
        return OPEN
      case 'queue_state':
        return queue
      case 'player_status':
        return { state: 'stopped', path: null, positionMs: 0, durationMs: null, volume: 1, outputDevice: null }
      case 'playlist_tree':
        return []
      case 'song_artwork':
        return new Uint8Array([1, 2, 3]).buffer
      case 'browse_home':
        return { recentlyAdded: [album('Ace', 'a1'), album('Zed', 'z1')], recentlyPlayed: [], genres: [] } satisfies Home
      case 'browse_count':
        return args!.grid === 'artists' ? artists.length : 0
      case 'browse_page':
        return args!.grid === 'artists' ? artists.slice(args!.offset as number) : []
      case 'album_view':
        return args!.title === 'Ace' ? ace() : null
      case 'folder_listing':
        return { rootName: 'music', count: 2, subfolders: [], files: 2 }
      case 'folder_page':
        return songsOf(['a1', 'a2']).slice(args!.offset as number)
      case 'songs_by_id':
        return songsOf(args!.ids as string[])
      case 'song_details':
        return details(args!.id as string)
      case 'search_library':
        return {
          songs: songsOf(['s1']),
          moreSongs: false,
          artists: { items: [], more: false },
          albums: { items: [], more: false },
          suggestion: null,
        } satisfies SearchView
    }
  })
  vi.stubGlobal('URL', Object.assign(URL, { createObjectURL, revokeObjectURL }))
})

afterEach(() => vi.unstubAllGlobals())

const artworkReads = (id: string) => invoke.mock.calls.filter(([c, a]) => c === 'song_artwork' && a.id === id).length

describe('after a save, at once', () => {
  it('updates the Album page: its Song table and its artwork', async () => {
    render(<App />)
    const added = await screen.findByRole('region', { name: 'Recently added' })
    await userEvent.click(within(added).getByRole('link', { name: /Ace/ }))
    expect(await screen.findByRole('cell', { name: 'First' })).toBeInTheDocument()
    const header = () => screen.getByRole('heading', { level: 1, name: 'Ace' }).closest('header') ?? document.body
    await waitFor(() => expect(header().querySelector('img')).toHaveAttribute('src'))
    const before = header().querySelector('img')!.getAttribute('src')

    titles.a1 = 'First (Live)'
    saved(['a1', 'a2'], ['a1'])

    expect(await screen.findByRole('cell', { name: 'First (Live)' }, AT_ONCE)).toBeInTheDocument()
    await waitFor(() => expect(header().querySelector('img')!.getAttribute('src')).not.toBe(before), AT_ONCE)
  })

  it('updates artwork already on screen in a Browse shelf, reading only the changed covers again', async () => {
    render(<App />)
    const added = await screen.findByRole('region', { name: 'Recently added' })
    const tileArt = (name: RegExp) => within(added).getByRole('link', { name }).querySelector('img')
    await waitFor(() => expect(tileArt(/Ace/)).toBeInTheDocument())
    await waitFor(() => expect(tileArt(/Zed/)).toBeInTheDocument())
    const [ace, zed] = [tileArt(/Ace/)!.getAttribute('src'), tileArt(/Zed/)!.getAttribute('src')]
    // Read once while the app runs (an earlier test may have read it already).
    const [aceReads, zedReads] = [artworkReads('a1'), artworkReads('z1')]

    saved(['a1'], ['a1'])

    await waitFor(() => expect(tileArt(/Ace/)!.getAttribute('src')).not.toBe(ace), AT_ONCE)
    expect(artworkReads('a1')).toBe(aceReads + 1)
    expect(tileArt(/Zed/)!.getAttribute('src')).toBe(zed)
    expect(artworkReads('z1')).toBe(zedReads)
  })

  it('updates a Browse grid', async () => {
    render(<App />)
    await userEvent.click(within(screen.getByRole('navigation', { name: 'Library' })).getByRole('link', { name: 'Artists' }))
    const grid = await screen.findByRole('list', { name: 'Artists' })
    expect(await within(grid).findByRole('link', { name: /Alpha/ })).toBeInTheDocument()

    artists = [{ ...artists[0], name: 'Alpha Prime' }]
    saved(['a1'])

    expect(await within(grid).findByRole('link', { name: /Alpha Prime/ }, AT_ONCE)).toBeInTheDocument()
  })

  it('updates the Files view', async () => {
    localStorage.setItem('files.expanded', JSON.stringify({ 'lib-1': [''] }))
    render(<App />)
    await userEvent.click(within(screen.getByRole('navigation', { name: 'Library' })).getByRole('link', { name: 'Files' }))
    expect(await screen.findByRole('gridcell', { name: 'Second' })).toBeInTheDocument()

    titles.a2 = 'Second Take'
    saved(['a2'])

    expect(await screen.findByRole('gridcell', { name: 'Second Take' }, AT_ONCE)).toBeInTheDocument()
  })

  it('updates Search results', async () => {
    render(
      <RouterProvider>
        <SearchPage query="von" library={{ status: OPEN } as Library} player={{} as never} />
      </RouterProvider>,
    )
    expect(await screen.findByRole('cell', { name: 'Von dutch' })).toBeInTheDocument()

    titles.s1 = 'Von Dutch (Remix)'
    saved(['s1'])

    expect(await screen.findByRole('cell', { name: 'Von Dutch (Remix)' }, AT_ONCE)).toBeInTheDocument()
  })

  it('updates the now-playing panel, its artwork and the Queue', async () => {
    queue = {
      ...STOPPED,
      entries: [
        { id: 'e1', song: 's1', artist: 'Alpha', origin: { type: 'user' } },
        { id: 'e2', song: 's2', artist: 'Alpha', origin: { type: 'user' } },
      ],
      currentIndex: 0,
      status: 'paused',
      current: row('s1', titles.s1),
    }
    function Sidebar() {
      // As the app does.
      useCoverChanges()
      const player = usePlayer()
      // One showing Details, one the Queue, to watch both at once.
      return (
        <>
          <NowPlayingSidebar player={player} open tab="details" onTab={() => {}} />
          <NowPlayingSidebar player={player} open tab="queue" onTab={() => {}} />
        </>
      )
    }
    render(
      <RouterProvider>
        <Sidebar />
      </RouterProvider>,
    )
    const panel = await screen.findByRole('tabpanel', { name: 'Details' })
    expect(await within(panel).findByRole('link', { name: 'Von dutch' })).toBeInTheDocument()
    const art = await within(panel).findByRole('img', { name: 'Artwork of Von dutch' })
    const before = art.getAttribute('src')
    const queueList = screen.getByRole('list', { name: 'Queue' })
    expect(await within(queueList).findByText('Apple')).toBeInTheDocument()

    titles.s1 = 'Von Dutch (Remix)'
    titles.s2 = 'Apple (A. G. Cook Remix)'
    queue = { ...queue, current: row('s1', titles.s1) }
    saved(['s1', 's2'], ['s1'])

    expect(await within(panel).findByRole('link', { name: 'Von Dutch (Remix)' }, AT_ONCE)).toBeInTheDocument()
    expect(await within(queueList).findByText('Apple (A. G. Cook Remix)', {}, AT_ONCE)).toBeInTheDocument()
    await waitFor(
      () => expect(within(panel).getByRole('img', { name: 'Artwork of Von Dutch (Remix)' }).getAttribute('src')).not.toBe(before),
      AT_ONCE,
    )
    expect(revokeObjectURL).toHaveBeenCalledWith(before)
  })
})

describe('reading again when Songs change', () => {
  afterEach(() => vi.useRealTimers())

  it('reads at once, then at most once a second while changes keep coming, with one last read', async () => {
    vi.useFakeTimers()
    const run = vi.fn()
    const stop = onSongsChanged(run)
    await vi.advanceTimersByTimeAsync(0)
    const send = (payload: SongsChanged | null) => listeners.get('songs-changed')?.forEach((h) => h({ payload }))

    send({ songs: ['a'], covers: [] })
    expect(run).toHaveBeenCalledTimes(1)
    expect(run).toHaveBeenLastCalledWith({ songs: ['a'], covers: [] })

    // A scan's batches: merged into one read at the end of the wait.
    send({ songs: ['b'], covers: ['b'] })
    send({ songs: ['c'], covers: [] })
    expect(run).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(REFRESH_MS)
    expect(run).toHaveBeenCalledTimes(2)
    expect(run).toHaveBeenLastCalledWith({ songs: ['b', 'c'], covers: ['b'] })

    // An event that doesn't say which Songs makes the merged read about all of them.
    send({ songs: ['d'], covers: [] })
    send(null)
    await vi.advanceTimersByTimeAsync(REFRESH_MS)
    expect(run).toHaveBeenLastCalledWith(null)

    // Quiet for a while: the next change is read at once again.
    await vi.advanceTimersByTimeAsync(REFRESH_MS)
    send({ songs: ['e'], covers: [] })
    expect(run).toHaveBeenCalledTimes(4)
    stop()
  })
})
