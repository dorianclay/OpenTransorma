import { act, fireEvent, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { LibraryStatus } from '../api'
import type { Library } from '../library'
import { RouterProvider } from '../router'
import { useRouter } from '../routes'
import { fakePlayer, songRow } from '../shell/testing'
import type { SearchView } from './api'
import { SearchBox } from './SearchBox'
import { SearchPage } from './SearchPage'

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => {} }))

const EMPTY: SearchView = {
  songs: [],
  moreSongs: false,
  artists: { items: [], more: false },
  albums: { items: [], more: false },
  suggestion: null,
}

const DAFT: SearchView = {
  songs: [
    songRow('s1', 'One More Time', { artist: 'Daft Punk' }),
    songRow('s2', 'Digital Love', { artist: 'Daft Punk', status: 'missing' }),
  ],
  moreSongs: false,
  artists: { items: [{ name: 'Daft Punk' }], more: false },
  albums: { items: [{ title: 'Discovery', albumArtist: 'Daft Punk' }], more: false },
  suggestion: null,
}

/** What `search_library` answers, by query. */
let answers: Record<string, SearchView | null>

beforeEach(() => {
  answers = { daft: DAFT, jornee: { ...EMPTY, suggestion: 'Journée' } }
  invoke.mockReset()
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    switch (cmd) {
      case 'search_library':
        const query = args!.query as string
        return query in answers ? answers[query] : EMPTY
      case 'queue_play':
        return {}
      case 'song_details':
        return args!.id === 's1'
          ? { song: DAFT.songs[0], album: { title: 'Discovery', albumArtist: 'Daft Punk' } }
          : { song: DAFT.songs[1], album: null }
      case 'playlist_tree':
        return []
    }
  })
})

const searches = () => invoke.mock.calls.filter(([cmd]) => cmd === 'search_library')

/** Shows where the app has navigated to. */
function Where() {
  const { route } = useRouter()
  return <output aria-label="Route">{JSON.stringify(route)}</output>
}

function showBox() {
  render(
    <RouterProvider>
      <SearchBox />
      <Where />
    </RouterProvider>,
  )
  return screen.getByRole('searchbox', { name: 'Search' })
}

const route = () => JSON.parse(screen.getByRole('status', { name: 'Route' }).textContent!)

describe('the search drop-down', () => {
  it('groups the best Artists, Albums and Songs, marking Missing Songs', async () => {
    const box = showBox()
    await userEvent.type(box, 'daft')

    const list = await screen.findByRole('listbox', { name: 'Search results' })
    const group = (name: string) => within(within(list).getByRole('group', { name })).getAllByRole('option')
    expect(group('Artists').map((o) => o.textContent)).toEqual(['Daft Punk'])
    expect(group('Albums').map((o) => o.textContent)).toEqual(['DiscoveryDaft Punk'])
    expect(group('Songs').map((o) => o.textContent)).toEqual(['One More TimeDaft Punk', 'Digital Love (missing)Daft Punk'])
    expect(within(list).getByRole('option', { name: 'Show all results for “daft”' })).toBeInTheDocument()
    expect(searches()).toEqual([
      ['search_library', { query: 'daft', limits: { songs: 6, artists: 4, albums: 4 }, latestOnly: true }],
    ])
  })

  it('searches once a burst of typing pauses, not on every key of the burst', async () => {
    const box = showBox()
    act(() => box.focus())
    fireEvent.change(box, { target: { value: 'd' } })
    fireEvent.change(box, { target: { value: 'da' } })
    fireEvent.change(box, { target: { value: 'daft' } })
    await screen.findByRole('listbox')
    expect(searches().map(([, args]) => args.query)).toEqual(['daft'])
  })

  it('keeps only the answer to the newest query, whatever order answers arrive in', async () => {
    const pending = new Map<string, (view: SearchView | null) => void>()
    invoke.mockImplementation(
      (cmd: string, args?: Record<string, unknown>) =>
        new Promise((resolve) => {
          if (cmd === 'search_library') pending.set(args!.query as string, resolve)
        }),
    )
    const box = showBox()
    act(() => box.focus())
    fireEvent.change(box, { target: { value: 'dig' } })
    await vi.waitFor(() => expect(pending.has('dig')).toBe(true))
    fireEvent.change(box, { target: { value: 'daft' } })
    await vi.waitFor(() => expect(pending.has('daft')).toBe(true))

    await act(async () => pending.get('daft')!(DAFT))
    // The older answer arrives last, and is dropped.
    await act(async () => pending.get('dig')!({ ...EMPTY, artists: { items: [{ name: 'Digweed' }], more: false } }))

    const list = screen.getByRole('listbox')
    expect(within(list).getByRole('option', { name: 'Daft Punk' })).toBeInTheDocument()
    expect(within(list).queryByRole('option', { name: 'Digweed' })).not.toBeInTheDocument()
  })

  it('ignores a search the Library skipped because a newer one overtook it', async () => {
    answers.daft = null
    const box = showBox()
    await userEvent.type(box, 'daft')
    await vi.waitFor(() => expect(searches()).toHaveLength(1))
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
  })

  it('moves through the options with the arrow keys and opens the one picked with Enter', async () => {
    const box = showBox()
    await userEvent.type(box, 'daft')
    await screen.findByRole('listbox')

    await userEvent.keyboard('{ArrowDown}{ArrowDown}')
    const album = screen.getByRole('option', { name: /^Discovery/ })
    expect(album).toHaveAttribute('aria-selected', 'true')
    expect(box).toHaveAttribute('aria-activedescendant', album.id)

    await userEvent.keyboard('{Enter}')
    expect(route()).toEqual({ view: 'album', artist: 'Daft Punk', title: 'Discovery' })
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
  })

  it('opens the results page on Enter with nothing picked, and closes with Escape', async () => {
    const box = showBox()
    await userEvent.type(box, 'daft')
    await screen.findByRole('listbox')
    await userEvent.keyboard('{Escape}')
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
    expect(box).toHaveFocus()

    await userEvent.keyboard('{Enter}')
    expect(route()).toEqual({ view: 'search', query: 'daft' })
  })

  it('opens a Song on an Album at that Album, with the Song to highlight', async () => {
    const box = showBox()
    await userEvent.type(box, 'daft')
    await userEvent.click(await screen.findByRole('option', { name: /^One More Time/ }))
    await vi.waitFor(() =>
      expect(route()).toEqual({ view: 'album', artist: 'Daft Punk', title: 'Discovery', song: 's1' }),
    )
    expect(invoke).not.toHaveBeenCalledWith('queue_play', expect.anything())
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument()
  })

  it('opens a Song on no Album at its Song page, with Enter too', async () => {
    const box = showBox()
    await userEvent.type(box, 'daft')
    await screen.findByRole('listbox')
    // Artist, Album, then the Songs.
    await userEvent.keyboard('{ArrowDown}{ArrowDown}{ArrowDown}{ArrowDown}{Enter}')
    await vi.waitFor(() => expect(route()).toEqual({ view: 'song', id: 's2' }))
    expect(invoke).not.toHaveBeenCalledWith('queue_play', expect.anything())
  })

  it('plays a Song from its Play button or Shift+Enter, the shown Songs as a Queue started from the search', async () => {
    const box = showBox()
    await userEvent.type(box, 'daft')
    await userEvent.click(await screen.findByRole('button', { name: 'Play Digital Love' }))
    expect(invoke).toHaveBeenCalledWith('queue_play', {
      songs: ['s1', 's2'],
      start: 1,
      source: { kind: 'search', query: 'daft' },
    })
    expect(route()).toEqual({ view: 'home' })

    invoke.mockClear()
    await userEvent.type(box, ' ')
    await userEvent.keyboard('{Backspace}')
    await screen.findByRole('listbox')
    await userEvent.keyboard('{ArrowDown}{ArrowDown}{ArrowDown}{Shift>}{Enter}{/Shift}')
    expect(invoke).toHaveBeenCalledWith('queue_play', {
      songs: ['s1', 's2'],
      start: 0,
      source: { kind: 'search', query: 'daft' },
    })
    expect(route()).toEqual({ view: 'home' })
  })

  it('offers "Did you mean" in the Library’s spelling when nothing matches', async () => {
    const box = showBox()
    await userEvent.type(box, 'jornee')

    expect(await screen.findByText('Nothing matches “jornee”.')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('option', { name: 'Did you mean Journée?' }))
    expect(box).toHaveValue('Journée')
    await vi.waitFor(() => expect(searches().at(-1)?.[1].query).toBe('Journée'))
  })
})

const OPEN: LibraryStatus = {
  state: 'open',
  libraryId: 'lib-1',
  rootFolder: '/music',
  readOnly: null,
  divergence: null,
  activity: { kind: 'idle' },
}

function showPage(query: string, status: LibraryStatus = OPEN) {
  const library = { status } as Library
  render(
    <RouterProvider>
      <SearchPage query={query} library={library} player={fakePlayer()} />
      <Where />
    </RouterProvider>,
  )
}

describe('the results page', () => {
  it('lists Artists, Albums and Songs, Missing Songs marked', async () => {
    showPage('daft')
    expect(await screen.findByRole('link', { name: 'Discovery' })).toBeInTheDocument()
    const artists = screen.getByRole('region', { name: 'Artists' })
    expect(within(artists).getByRole('link', { name: 'Daft Punk' })).toBeInTheDocument()
    const songs = screen.getByRole('table', { name: 'Songs' })
    const missing = within(songs).getByRole('cell', { name: /^Digital Love/ })
    expect(within(missing).getByText('(missing)')).toBeInTheDocument()
    expect(searches()).toEqual([
      ['search_library', { query: 'daft', limits: { songs: 500, artists: 30, albums: 30 }, latestOnly: false }],
    ])
  })

  it('plays the listed Songs from the one double-clicked, started from the search', async () => {
    showPage('daft')
    await userEvent.dblClick(await screen.findByRole('cell', { name: 'One More Time' }))
    expect(invoke).toHaveBeenCalledWith('queue_play', {
      songs: ['s1', 's2'],
      start: 0,
      source: { kind: 'search', query: 'daft' },
    })
  })

  it('says how many Songs it shows when more match', async () => {
    answers.daft = { ...DAFT, moreSongs: true }
    showPage('daft')
    expect(await screen.findByText(/Showing the best 2 songs\./)).toBeInTheDocument()
  })

  it('offers "Did you mean" when nothing matches', async () => {
    showPage('jornee')
    expect(await screen.findByText('Nothing in your library matches “jornee”.')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('link', { name: 'Journée' }))
    expect(route()).toEqual({ view: 'search', query: 'Journée' })
  })

  it('asks for a Library when none is open, without searching', async () => {
    showPage('daft', { state: 'noLibrary' })
    expect(screen.getByText('Open a library to search it.')).toBeInTheDocument()
    await act(async () => {})
    expect(searches()).toHaveLength(0)
  })
})
