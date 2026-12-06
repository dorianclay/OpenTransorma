import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import App from '../App'
import type { LibraryStatus, QueueView, SongRow } from '../api'
import type { AlbumView, ArtistView, Home, SongView, TaggedView, Tile } from './api'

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

function emit(name: string, payload: unknown) {
  act(() => listeners.get(name)?.forEach((h) => h({ payload })))
}

const row = (id: string, title: string | null, over: Partial<SongRow> = {}): SongRow => ({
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

const album = (name: string, over: Partial<Tile> = {}): Tile => ({
  name,
  key: `alpha\u001f${name.toLowerCase()}`,
  albumArtist: 'Alpha',
  year: 2001,
  songs: 2,
  cover: `${name}-cover`,
  ...over,
})
const facet = (name: string, songs: number): Tile => ({
  name,
  key: name.toLowerCase(),
  albumArtist: null,
  year: null,
  songs,
  cover: null,
})

const HOME: Home = {
  recentlyAdded: [album('Ace'), album('Zed', { year: null })],
  recentlyPlayed: [],
  genres: [facet('House', 3)],
}
const ACE: AlbumView = {
  key: 'alpha\u001face',
  title: 'Ace',
  albumArtist: 'Alpha',
  isCompilation: false,
  year: 2001,
  durationMs: 120_000,
  cover: 'a1',
  songs: [row('a1', 'First', { album: 'Ace' }), row('a2', 'Second', { album: 'Ace' })],
}
const ALPHA: ArtistView = {
  name: 'Alpha',
  key: 'alpha',
  songs: 5,
  albums: [album('Ace')],
  appearsOn: [album('Hits', { albumArtist: 'Various Artists', key: 'various artists\u001fhits' })],
  looseTracks: [row('l1', 'Loose One'), row('l2', 'Loose Two')],
}
const HOUSE: TaggedView = { name: 'House', key: 'house', songs: 3, artists: [facet('Alpha', 2), facet('Beta', 1)] }
const HOUSE_SONGS = [row('h1', 'Deep'), row('h2', 'Deeper'), row('h3', 'Deepest')]
const SONG: SongView = {
  details: {
    song: row('a1', 'First', { album: 'Ace', cloudOnly: true }),
    artists: ['Alpha'],
    album: { title: 'Ace', albumArtist: 'Alpha' },
    genres: ['House'],
    styles: [],
    tags: [{ field: 'TITLE', values: ['First'] }],
  },
  appearsOn: [album('Ace'), album('Now 1', { albumArtist: 'Various Artists' })],
  copies: [row('c1', 'First', { relPath: 'Comps/Now 1/04 First.flac' })],
  versions: [
    {
      song: row('v1', 'First (Extended Mix)'),
      label: 'Extended Mix',
      album: { title: 'Remixes', albumArtist: 'Alpha' },
      linked: true,
    },
    { song: row('v2', 'First (Live)'), label: 'Live', album: null, linked: false },
  ],
}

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

let artists: Tile[]

beforeEach(() => {
  invoke.mockReset()
  listeners.clear()
  artists = [facet('Alpha', 5), facet('Beta', 1)]
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    switch (cmd) {
      case 'library_status':
        return OPEN
      case 'queue_state':
      case 'browse_play':
      case 'queue_play_next':
      case 'queue_add':
        return EMPTY_QUEUE
      case 'browse_add_to_queue':
        return ({ album: 2, artist: 5, genre: 3 } as Record<string, number>)[(args!.source as { kind: string }).kind] ?? 0
      case 'player_status':
        return { state: 'stopped', path: null, positionMs: 0, durationMs: null, volume: 1, outputDevice: null }
      case 'playlist_tree':
        return []
      case 'song_artwork':
        return new ArrayBuffer(0)
      case 'browse_home':
        return HOME
      case 'browse_count':
        return args!.grid === 'artists' ? artists.length : 0
      case 'browse_page':
        return args!.grid === 'artists' ? artists.slice(args!.offset as number) : []
      case 'artist_view':
        return args!.name === 'Alpha' ? ALPHA : null
      case 'album_view':
        return args!.title === 'Ace' ? ACE : null
      case 'tagged_view':
        return args!.kind === 'genre' && args!.name === 'House' ? HOUSE : null
      case 'tagged_songs': {
        const offset = args!.offset as number
        return HOUSE_SONGS.slice(offset, offset + (args!.limit as number))
      }
      case 'song_view':
        return args!.id === 'a1' ? SONG : null
    }
  })
})

const tabs = () => screen.getByRole('navigation', { name: 'Library' })
const playCalls = () => invoke.mock.calls.filter(([c]) => c === 'browse_play').map(([, a]) => a)

async function openTab(name: string) {
  render(<App />)
  await userEvent.click(within(tabs()).getByRole('link', { name }))
}

describe('Home', () => {
  it('shows shelves of recent Albums and Genres that open their pages', async () => {
    render(<App />)
    const added = await screen.findByRole('region', { name: 'Recently added' })
    expect(within(added).getByRole('link', { name: /Ace/ })).toHaveTextContent('Alpha · 2001')
    expect(screen.getByRole('region', { name: 'Recently played' })).toHaveTextContent('Albums you play will show up here.')
    expect(within(screen.getByRole('region', { name: 'Genres' })).getByRole('link', { name: /House/ })).toHaveTextContent(
      '3 songs',
    )
    expect(screen.getByText('core not connected')).toBeInTheDocument()

    await userEvent.click(within(added).getByRole('link', { name: /Ace/ }))
    expect(await screen.findByRole('heading', { level: 1, name: 'Ace' })).toBeInTheDocument()
    expect(invoke).toHaveBeenCalledWith('album_view', { artist: 'Alpha', title: 'Ace' })
  })
})

describe('Grids', () => {
  it('lists every Artist as a tile, a page at a time, and reads them again as Songs change', async () => {
    await openTab('Artists')
    const grid = await screen.findByRole('list', { name: 'Artists' })
    expect(await within(grid).findByRole('link', { name: /Alpha/ })).toHaveTextContent('5 songs')
    expect(within(grid).getByRole('link', { name: /Beta/ })).toHaveTextContent('1 song')
    expect(invoke).toHaveBeenCalledWith('browse_page', { grid: 'artists', offset: 0, limit: 200 })

    artists = [...artists, facet('Gamma', 2)]
    emit('songs-changed', null)
    expect(await within(grid).findByRole('link', { name: /Gamma/ }, { timeout: 3000 })).toBeInTheDocument()

    await userEvent.click(within(grid).getByRole('link', { name: /Alpha/ }))
    expect(await screen.findByRole('heading', { level: 1, name: 'Alpha' })).toBeInTheDocument()
    expect(within(tabs()).getByRole('link', { name: 'Artists' })).toHaveAttribute('aria-current', 'page')
  })

  it('lays tiles out in as many equal columns as fit, rows as tall as the tiles', async () => {
    // 12 Artists in a 1000px-wide view: 5 columns of 184px, so rows of 184 + 64.
    artists = Array.from({ length: 12 }, (_, i) => facet(`Artist ${String(i).padStart(2, '0')}`, 1))
    await openTab('Artists')
    const grid = await screen.findByRole('list', { name: 'Artists' })
    await within(grid).findByRole('link', { name: /Artist 11/ })
    const rows = grid.querySelectorAll<HTMLElement>('.tile-grid-row')
    expect(rows).toHaveLength(3)
    rows.forEach((r, i) => {
      expect(r.style.gridTemplateColumns).toMatch(/^repeat\(5, minmax\(0(px)?, 1fr\)\)$/)
      expect(r.style.transform).toBe(`translateY(${i * 248}px)`)
    })
    expect(within(rows[2]).getAllByRole('listitem')).toHaveLength(2)
  })

  it('says so when there is nothing to show', async () => {
    await openTab('Styles')
    expect(await screen.findByText('No styles yet.')).toBeInTheDocument()
  })
})

describe('Artist page', () => {
  it('shows Albums, then Appears on, then Singles & Loose Tracks, and plays from the Artist', async () => {
    await openTab('Artists')
    await userEvent.click(await screen.findByRole('link', { name: /Alpha/ }))

    expect(await screen.findByText('5 songs · 2 albums')).toBeInTheDocument()
    const sections = screen.getAllByRole('region').map((r) => r.getAttribute('aria-label'))
    expect(sections.indexOf('Albums')).toBeLessThan(sections.indexOf('Appears on'))
    expect(sections.indexOf('Appears on')).toBeLessThan(sections.indexOf('Singles & loose tracks'))
    expect(within(screen.getByRole('region', { name: 'Albums' })).getByRole('link', { name: /Ace/ })).toBeInTheDocument()

    // The loose tracks come last in the Artist's play order.
    await userEvent.dblClick(screen.getByRole('cell', { name: 'Loose Two' }))
    expect(playCalls()).toEqual([{ source: { kind: 'artist', key: 'alpha' }, start: 4, shuffle: false }])

    await userEvent.click(screen.getByRole('button', { name: 'Shuffle play' }))
    expect(playCalls()[1]).toEqual({ source: { kind: 'artist', key: 'alpha' }, start: 0, shuffle: true })

    await userEvent.click(screen.getByRole('button', { name: 'Add to queue' }))
    expect(invoke).toHaveBeenCalledWith('browse_add_to_queue', { source: { kind: 'artist', key: 'alpha' } })
    expect(await screen.findByText('Added 5 songs to the queue')).toBeInTheDocument()
  })

  it('still has a header when no Song is on it any more', async () => {
    render(<App />)
    await screen.findByRole('region', { name: 'Recently added' })
    // A jump-link from the Album page leads here.
    await userEvent.click(within(screen.getByRole('region', { name: 'Recently added' })).getByRole('link', { name: /Zed/ }))
    expect(await screen.findByText('No songs in your library have this album.')).toBeInTheDocument()
    expect(screen.getByRole('heading', { level: 1, name: 'Zed' })).toBeInTheDocument()
  })
})

describe('Album page', () => {
  it('lists its Songs and plays them as an Album, from the one double-clicked', async () => {
    render(<App />)
    await userEvent.click(await screen.findByRole('link', { name: /Ace/ }))

    expect(await screen.findByRole('cell', { name: 'First' })).toBeInTheDocument()
    const hero = screen.getByRole('heading', { level: 1, name: 'Ace' }).closest('header')!
    expect(hero).toHaveTextContent('Alpha · 2001 · 2 songs · 2:00')
    expect(within(hero).getByRole('link', { name: 'Alpha' })).toBeInTheDocument()

    await userEvent.click(within(hero).getByRole('button', { name: 'Play' }))
    await userEvent.dblClick(screen.getByRole('cell', { name: 'Second' }))
    expect(playCalls()).toEqual([
      { source: { kind: 'album', key: 'alpha\u001face' }, start: 0, shuffle: false },
      { source: { kind: 'album', key: 'alpha\u001face' }, start: 1, shuffle: false },
    ])
  })

  it('adds its Songs to the end of the Queue without replacing it', async () => {
    render(<App />)
    await userEvent.click(await screen.findByRole('link', { name: /Ace/ }))
    const hero = (await screen.findByRole('heading', { level: 1, name: 'Ace' })).closest('header')!
    const buttons = within(hero).getAllByRole('button').map((b) => b.textContent)
    expect(buttons.slice(0, 3)).toEqual(['Play', 'Shuffle play', 'Add to queue'])

    await userEvent.click(within(hero).getByRole('button', { name: 'Add to queue' }))
    expect(invoke).toHaveBeenCalledWith('browse_add_to_queue', { source: { kind: 'album', key: 'alpha\u001face' } })
    expect(await screen.findByText('Added 2 songs to the queue')).toBeInTheDocument()
    expect(playCalls()).toEqual([])
  })

  it('queues one row, or the selection in the order shown, from the row menu', async () => {
    render(<App />)
    await userEvent.click(await screen.findByRole('link', { name: /Ace/ }))
    fireEvent.contextMenu(await screen.findByRole('cell', { name: 'Second' }))
    await userEvent.click(await screen.findByRole('menuitem', { name: 'Play next' }))
    expect(invoke).toHaveBeenCalledWith('queue_play_next', { songs: ['a2'] })
    expect(await screen.findByText('Playing 1 song next')).toBeInTheDocument()

    // Selected from the bottom up, queued top down.
    await userEvent.click(screen.getByRole('cell', { name: 'Second' }))
    fireEvent.click(screen.getByRole('cell', { name: 'First' }), { metaKey: true })
    fireEvent.contextMenu(screen.getByRole('cell', { name: 'First' }))
    expect(screen.queryByRole('menuitem', { name: 'Show song details' })).toBeNull()
    await userEvent.click(screen.getByRole('menuitem', { name: 'Add to end of queue' }))
    expect(invoke).toHaveBeenCalledWith('queue_add', { songs: ['a1', 'a2'] })
    expect(await screen.findByText('Added 2 songs to the queue')).toBeInTheDocument()
  })

  it('opens a Song page from the row menu', async () => {
    render(<App />)
    await userEvent.click(await screen.findByRole('link', { name: /Ace/ }))
    fireEvent.contextMenu(await screen.findByRole('cell', { name: 'First' }))
    await userEvent.click(await screen.findByRole('menuitem', { name: 'Show song details' }))

    expect(await screen.findByRole('heading', { level: 1, name: 'First' })).toBeInTheDocument()
    expect(invoke).toHaveBeenCalledWith('song_view', { id: 'a1' })
  })

  it('opens from the player bar with the playing Song highlighted; a Song on no Album opens its page', async () => {
    let current = ACE.songs[1]
    const answer = invoke.getMockImplementation()!
    invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'queue_state') {
        const entries = [{ id: 'e1', song: current.id, artist: 'Alpha', origin: { type: 'user' } }]
        return { ...EMPTY_QUEUE, entries, currentIndex: 0, status: 'paused', current }
      }
      if (cmd === 'song_details') {
        const album = current.id === 'a2' ? { title: 'Ace', albumArtist: 'Alpha' } : null
        return { song: current, artists: ['Alpha'], album, genres: [], styles: [], tags: [] }
      }
      return answer(cmd, args)
    })
    render(<App />)
    const bar = screen.getByRole('contentinfo', { name: 'Player' })
    await userEvent.click(await within(bar).findByRole('button', { name: 'Second' }))

    // The cell, not the heading: while the Album loads its header is drawn already, then replaced.
    await screen.findByRole('cell', { name: 'First' })
    expect(screen.getByRole('heading', { level: 1, name: 'Ace' })).toBeInTheDocument()
    const second = (await screen.findByRole('cell', { name: 'Second' })).closest('[role="row"]')!
    await waitFor(() => expect(second).toHaveAttribute('aria-selected', 'true'))
    expect(screen.getByRole('cell', { name: 'First' }).closest('[role="row"]')).not.toHaveAttribute('aria-selected')
    // Opening is not playing.
    expect(playCalls()).toEqual([])

    current = { ...ACE.songs[0], id: 'a1', title: 'First' }
    emit('queue-event', { type: 'changed' })
    await userEvent.click(await within(bar).findByRole('button', { name: 'First' }))
    expect(await screen.findByRole('heading', { level: 1, name: 'First' })).toBeInTheDocument()
    expect(invoke).toHaveBeenCalledWith('song_view', { id: 'a1' })
  })

  it('follows its Songs to the new Album after an edit renames it', async () => {
    render(<App />)
    await userEvent.click(await screen.findByRole('link', { name: /Ace/ }))
    expect(await screen.findByRole('cell', { name: 'First' })).toBeInTheDocument()

    // The edit renamed the Album: "Ace" is gone, its Songs are on "Ace II".
    const before = invoke.getMockImplementation()!
    invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'album_view') return args!.title === 'Ace II' ? { ...ACE, title: 'Ace II' } : null
      if (cmd === 'song_view') return { ...SONG, details: { ...SONG.details, album: { title: 'Ace II', albumArtist: 'Alpha' } } }
      return before(cmd, args)
    })
    emit('songs-changed', null)

    await waitFor(() => expect(invoke).toHaveBeenCalledWith('album_view', { artist: 'Alpha', title: 'Ace II' }), {
      timeout: 3000,
    })
    expect(await screen.findByRole('cell', { name: 'First' })).toBeInTheDocument()
    expect(screen.getByRole('heading', { level: 1, name: 'Ace II' })).toBeInTheDocument()
  })
})

describe('Genre page', () => {
  it('names its Artists and pages its Songs, playing from the Genre', async () => {
    render(<App />)
    await userEvent.click(await within(await screen.findByRole('region', { name: 'Genres' })).findByRole('link', { name: /House/ }))

    const chips = await screen.findByRole('list', { name: 'Artists' })
    expect(within(chips).getAllByRole('link').map((a) => a.textContent)).toEqual(['Alpha2', 'Beta1'])
    expect(await screen.findByRole('cell', { name: 'Deepest' })).toBeInTheDocument()
    expect(invoke).toHaveBeenCalledWith('tagged_songs', { kind: 'genre', key: 'house', offset: 0, limit: 200 })

    await userEvent.dblClick(screen.getByRole('cell', { name: 'Deeper' }))
    expect(playCalls()).toEqual([{ source: { kind: 'genre', key: 'house' }, start: 1, shuffle: false }])

    await userEvent.click(screen.getByRole('button', { name: 'Add to queue' }))
    expect(invoke).toHaveBeenCalledWith('browse_add_to_queue', { source: { kind: 'genre', key: 'house' } })
    expect(await screen.findByText('Added 3 songs to the queue')).toBeInTheDocument()
  })
})

async function openSongPage() {
  render(<App />)
  await userEvent.click(await screen.findByRole('link', { name: /Ace/ }))
  fireEvent.contextMenu(await screen.findByRole('cell', { name: 'First' }))
  await userEvent.click(await screen.findByRole('menuitem', { name: 'Show song details' }))
}

describe('Song page', () => {
  it('shows every Album its Recording appears on, its file and its Tags', async () => {
    render(<App />)
    await userEvent.click(await screen.findByRole('link', { name: /Ace/ }))
    fireEvent.contextMenu(await screen.findByRole('cell', { name: 'First' }))
    await userEvent.click(await screen.findByRole('menuitem', { name: 'Show song details' }))

    const appears = await screen.findByRole('region', { name: 'Appears on' })
    expect(within(appears).getAllByRole('link').map((a) => a.title)).toEqual(['Ace', 'Now 1'])
    const details = screen.getByRole('region', { name: 'Details' })
    expect(within(details).getByRole('link', { name: 'Alpha/a1.flac' })).toBeInTheDocument()
    expect(within(details).getByText('Cloud-only')).toHaveClass('badge')
    expect(within(details).getByRole('link', { name: 'House' })).toBeInTheDocument()
    expect(screen.getByRole('region', { name: 'Tag details' })).toHaveTextContent('TITLE')
    expect(screen.getByRole('region', { name: 'Other copies' })).toHaveTextContent('Comps/Now 1/04 First.flac')

    await userEvent.click(screen.getByRole('button', { name: 'Play next' }))
    expect(invoke).toHaveBeenCalledWith('queue_play_next', { songs: ['a1'] })
  })

  it('unlinks another copy of its Recording, with Undo', async () => {
    const undo = { song: 'a1', other: 'c1', removed: [{ song: 'a1', other: 'c1', kind: 'link', decidedAt: 5 }] }
    const before = invoke.getMockImplementation()!
    invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'recording_unlink') return undo
      if (cmd === 'recording_undo') return undefined
      return before(cmd, args)
    })
    await openSongPage()
    const copies = await screen.findByRole('region', { name: 'Other copies' })
    await userEvent.click(within(copies).getByRole('button', { name: 'Unlink First' }))
    expect(invoke).toHaveBeenCalledWith('recording_unlink', { song: 'a1', other: 'c1' })

    const toast = await screen.findByText('Unlinked “First”: it’s no longer a copy of this recording')
    await userEvent.click(within(toast.parentElement!).getByRole('button', { name: 'Undo' }))
    expect(invoke).toHaveBeenCalledWith('recording_undo', { undo })
  })

  it('lists other versions with their labels and Albums, unlinks one, and links one by hand', async () => {
    const undo = { song: 'a1', other: 'v1', removed: [] }
    const before = invoke.getMockImplementation()!
    invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'version_unlink' || cmd === 'version_link') return { ...undo, other: args!.other }
      if (cmd === 'version_undo') return undefined
      if (cmd === 'search_library')
        return {
          songs: [row('a1', 'First'), row('v1', 'First (Extended Mix)'), row('d1', 'First (Dub)')],
          moreSongs: false,
          artists: { items: [], more: false },
          albums: { items: [], more: false },
          suggestion: null,
        }
      return before(cmd, args)
    })
    await openSongPage()
    const versions = await screen.findByRole('region', { name: 'Other versions' })
    const items = within(versions).getAllByRole('listitem')
    expect(items).toHaveLength(2)
    expect(within(items[0]).getByRole('link', { name: 'First (Extended Mix)' })).toHaveAttribute('href', '#/song/v1')
    expect(within(items[0]).getByText('Extended Mix')).toHaveClass('badge')
    expect(within(items[0]).getByRole('link', { name: 'Remixes' })).toHaveAttribute('href', '#/album/Alpha/Remixes')
    expect(items[1]).toHaveTextContent('on no album')
    // Listed through another version: nothing to unlink here.
    expect(within(items[1]).queryByRole('button', { name: /Unlink/ })).toBeNull()

    await userEvent.click(within(items[0]).getByRole('button', { name: 'Unlink First (Extended Mix)' }))
    expect(invoke).toHaveBeenCalledWith('version_unlink', { song: 'a1', other: 'v1' })
    const toast = await screen.findByText(/Unlinked “First \(Extended Mix\)”/)
    await userEvent.click(within(toast.parentElement!).getByRole('button', { name: 'Undo' }))
    expect(invoke).toHaveBeenCalledWith('version_undo', { undo })

    await userEvent.click(within(versions).getByRole('button', { name: 'Link a version…' }))
    const dialog = await screen.findByRole('dialog', { name: 'Link a version of “First”' })
    expect(within(dialog).getByRole('textbox', { name: 'Search the library' })).toHaveValue('First')
    // Neither the Song itself nor a version already listed is offered.
    const pick = await within(dialog).findByRole('button', { name: /First \(Dub\)/ })
    expect(within(dialog).getAllByRole('button', { name: /First/ })).toHaveLength(1)
    await userEvent.click(pick)
    expect(invoke).toHaveBeenCalledWith('version_link', { song: 'a1', other: 'd1' })
    expect(await screen.findByText('Linked “First (Dub)” as another version of “First”')).toBeInTheDocument()
  })

  it('offers no Unlink in a read-only Library', async () => {
    const before = invoke.getMockImplementation()!
    invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'library_status') return { ...OPEN, readOnly: { reason: 'openElsewhere', deviceName: 'Laptop' } }
      return before(cmd, args)
    })
    await openSongPage()
    const copies = await screen.findByRole('region', { name: 'Other copies' })
    await waitFor(() => expect(within(copies).getByRole('button', { name: 'Unlink First' })).toBeDisabled())
    const versions = screen.getByRole('region', { name: 'Other versions' })
    expect(within(versions).getByRole('button', { name: 'Link a version…' })).toBeDisabled()
    expect(within(versions).getByRole('button', { name: 'Unlink First (Extended Mix)' })).toBeDisabled()
  })
})
