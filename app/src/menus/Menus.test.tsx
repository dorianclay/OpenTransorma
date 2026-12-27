// The right-click menus (docs/spec/browse.md, "Right-click menus") in the whole app,
// against a fake backend.
import { act, createEvent, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import App from '../App'
import type { LibraryStatus, QueueView, SongDetails } from '../api'
import type { AlbumView, EntityInfo, Tile } from '../browse/api'
import { Menu, MenuItem } from '../playlists/Overlays'
import { closeDialog } from '../playlists/store'
import type { SearchView } from '../search/api'
import { songRow } from '../shell/testing'
import { fileManager } from './fileManager'
import { closeItemMenu } from './items'

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => {} }))
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn(), save: vi.fn() }))
vi.mock('@tauri-apps/plugin-updater', () => ({ check: async () => null }))
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ setTheme: async () => {} }) }))

const tile = (name: string, albumArtist: string | null = null): Tile => ({
  name,
  key: 'the UI never needs it',
  albumArtist,
  year: null,
  songs: 2,
  cover: null,
})

const FIRST = songRow('a1', 'First', { artist: 'Alpha, Beta', album: 'Ace' })
const SECOND = songRow('a2', 'Second', { artist: 'Alpha', album: 'Ace' })
const GONE = songRow('a3', 'Third', { artist: null, album: null, status: 'missing' })
const ACE: AlbumView = {
  key: 'alpha\u001face',
  title: 'Ace',
  albumArtist: 'Alpha',
  isCompilation: false,
  year: 2001,
  durationMs: 120_000,
  cover: null,
  songs: [FIRST, SECOND, GONE],
}
const DETAILS: SongDetails = {
  song: FIRST,
  artists: ['Alpha', 'Beta'],
  album: { title: 'Ace', albumArtist: 'Alpha' },
  genres: ['House'],
  styles: ['Deep House'],
  tags: [],
}
const FOUND: SearchView = {
  songs: [FIRST],
  moreSongs: false,
  artists: { items: [{ name: 'Alpha' }], more: false },
  albums: { items: [{ title: 'Ace', albumArtist: 'Alpha' }], more: false },
  suggestion: null,
}
const INFO: EntityInfo = {
  songs: 1200,
  durationMs: 3_725_000,
  firstYear: 1999,
  lastYear: 2003,
  genres: { names: ['House', 'Techno'], more: 3 },
  styles: { names: ['Deep House'], more: 0 },
  plays: 7,
  lastPlayedAt: null,
  firstAddedAt: Date.UTC(2026, 0, 5, 12),
  lastAddedAt: Date.UTC(2026, 0, 5, 13),
  formats: [
    { name: 'FLAC', songs: 1100 },
    { name: 'MP3', songs: 100 },
  ],
  folders: ['Alpha/Ace'],
}
const OPEN: LibraryStatus = {
  state: 'open',
  libraryId: 'lib-1',
  rootFolder: '/music',
  readOnly: null,
  divergence: null,
  activity: { kind: 'idle' },
}

let status: LibraryStatus
let queue: QueueView
/** What each named entity resolves to; null when it is gone. */
let resolve: (entity: Record<string, string>) => unknown

beforeEach(() => {
  status = OPEN
  queue = {
    entries: [],
    currentIndex: null,
    repeat: 'off',
    shuffle: false,
    canUndo: false,
    status: 'stopped',
    positionMs: 0,
    current: null,
  }
  resolve = (e) => ({ kind: e.kind, key: `${e.kind} key` })
  invoke.mockReset()
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    switch (cmd) {
      case 'library_status':
        return status
      case 'queue_state':
      case 'queue_play':
      case 'queue_play_next':
      case 'queue_add':
      case 'queue_jump_to':
      case 'queue_remove':
      case 'browse_play':
        return queue
      case 'player_status':
        return { state: 'stopped', path: null, positionMs: 0, durationMs: null, volume: 1, outputDevice: null }
      case 'playlist_tree':
        return []
      case 'song_artwork':
        return new ArrayBuffer(0)
      case 'browse_home':
        return { recentlyAdded: [tile('Ace', 'Alpha')], recentlyPlayed: [], genres: [tile('House')] }
      case 'browse_count':
        return 1
      case 'browse_page':
        return [tile(args!.grid === 'styles' ? 'Deep House' : 'Alpha')]
      case 'album_view':
        return ACE
      case 'artist_view':
        return { name: 'Alpha', key: 'alpha', songs: 3, albums: [tile('Ace', 'Alpha')], appearsOn: [], looseTracks: [] }
      case 'tagged_view':
        return { name: args!.name, key: 'k', songs: 1, artists: [tile('Alpha')] }
      case 'tagged_songs':
        return [FIRST]
      case 'song_details':
        return DETAILS
      case 'song_view':
        return { details: DETAILS, appearsOn: [], copies: [], versions: [] }
      case 'songs_by_id':
        return [FIRST, SECOND, GONE].filter((s) => (args!.ids as string[]).includes(s.id))
      case 'search_library':
        return FOUND
      case 'browse_resolve':
        return resolve(args!.entity as Record<string, string>)
      case 'browse_play_next':
      case 'browse_add_to_queue':
        return 3
      case 'browse_song_ids':
        return ['a1', 'a2', 'a3']
      case 'browse_info':
        return INFO
      case 'folder_listing':
        return { rootName: 'music', count: 0, subfolders: [], files: 0 }
    }
  })
})
// Both are kept outside React, so they would outlive a test.
afterEach(() =>
  act(() => {
    closeDialog()
    closeItemMenu()
  }),
)

const calls = (cmd: string) => invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args)
const items = (menu: HTMLElement) => within(menu).getAllByRole('menuitem').map((i) => i.textContent)
const item = (name: string) => screen.getByRole('menuitem', { name })
const choose = (name: string) => userEvent.click(item(name))

const ENTITY = ['Play', 'Shuffle play', 'Play next', 'Add to queue', 'Add to playlist…', 'Info']
const ALBUM = [...ENTITY, 'Go to artist', 'Edit album…', 'Look up online…']
const SONG = [
  'Play',
  'Play next',
  'Add to queue',
  'Add to playlist…',
  'Go to album',
  'Go to artist',
  'Show song details',
  'Show in Files',
  'Show in file manager',
  'Edit tags…',
  'Look up online…',
  'Add to housekeeping crate…',
]
const ACE_ENTITY = { kind: 'album', artist: 'Alpha', title: 'Ace' }

async function home() {
  render(<App />)
  return screen.findByRole('link', { name: /Ace/ })
}
async function openAlbum() {
  await userEvent.click(await home())
  await screen.findByRole('cell', { name: 'First' })
}
const openTab = (name: string) =>
  userEvent.click(within(screen.getByRole('navigation', { name: 'Library' })).getByRole('link', { name }))

/** Right-clicks, and says whether the webview's own menu would show. */
function webviewMenuShows(target: Element): boolean {
  const event = createEvent.contextMenu(target)
  fireEvent(target, event)
  return !event.defaultPrevented
}

describe("the webview's menu", () => {
  it('shows in text fields only', async () => {
    await home()
    const text = document.createElement('div')
    text.innerHTML =
      '<textarea></textarea><input type="text"><div contenteditable="true"><b>rich</b></div>' +
      '<input type="checkbox"><div contenteditable="false">plain</div>'
    document.body.append(text)
    for (const field of ['textarea', '[type=text]', 'b']) {
      expect(webviewMenuShows(text.querySelector(field)!), field).toBe(true)
    }
    expect(webviewMenuShows(screen.getByRole('searchbox', { name: 'Search' }))).toBe(true)

    for (const other of ['[type=checkbox]', '[contenteditable=false]']) {
      expect(webviewMenuShows(text.querySelector(other)!), other).toBe(false)
    }
    expect(webviewMenuShows(screen.getByRole('slider', { name: 'Volume' }))).toBe(false)
    expect(webviewMenuShows(document.body)).toBe(false)
    expect(webviewMenuShows(screen.getByRole('heading', { level: 1 }))).toBe(false)
    expect(webviewMenuShows(screen.getByRole('link', { name: 'Albums' }))).toBe(false)
    // Nothing there has a menu of the app's either.
    expect(screen.queryByRole('menu')).toBeNull()
    text.remove()
  })

  it('stays away in dialogs and in the menus themselves', async () => {
    fireEvent.contextMenu(await home())
    expect(webviewMenuShows(item('Info'))).toBe(false)
    await choose('Info')
    expect(webviewMenuShows(await screen.findByRole('dialog', { name: 'Ace' }))).toBe(false)
  })
})

describe('the menu of an Album, Artist, Genre or Style', () => {
  /** Right-clicks `target`; the menu's items, and the entity its Play resolves. */
  async function menuOf(target: HTMLElement) {
    fireEvent.contextMenu(target)
    const found = items(screen.getByRole('menu'))
    invoke.mockClear()
    await choose('Play')
    await waitFor(() => expect(calls('browse_play')).toHaveLength(1))
    expect(screen.queryByRole('menu')).toBeNull()
    return [found, calls('browse_resolve')[0].entity]
  }

  it('is on tiles and page headers', async () => {
    const ace = await home()
    expect(await menuOf(ace)).toEqual([ALBUM, ACE_ENTITY])
    const house = screen.getByRole('link', { name: /House2/ })
    expect(await menuOf(house)).toEqual([ENTITY, { kind: 'genre', name: 'House' }])

    await userEvent.click(ace)
    await screen.findByRole('cell', { name: 'First' })
    expect(await menuOf(screen.getByRole('heading', { level: 1, name: 'Ace' }))).toEqual([ALBUM, ACE_ENTITY])

    await openTab('Styles')
    const style = await screen.findByRole('link', { name: /Deep House/ })
    expect(await menuOf(style)).toEqual([ENTITY, { kind: 'style', name: 'Deep House' }])
    await userEvent.click(style)
    await screen.findByRole('cell', { name: 'First' })
    const heading = screen.getByRole('heading', { level: 1, name: 'Deep House' })
    expect(await menuOf(heading)).toEqual([ENTITY, { kind: 'style', name: 'Deep House' }])
    // The page's Artists, as chips.
    const chip = within(screen.getByRole('list', { name: 'Artists' })).getByRole('link', { name: /Alpha/ })
    expect(await menuOf(chip)).toEqual([ENTITY, { kind: 'artist', name: 'Alpha' }])
  })

  it('is on jump-links that stand alone', async () => {
    queue = { ...queue, entries: [{ id: 'e1', song: 'a1', artist: null, origin: { type: 'user' } }], currentIndex: 0, current: FIRST }
    await openAlbum()
    const hero = screen.getByRole('heading', { level: 1, name: 'Ace' }).closest('header')!
    const alpha = { kind: 'artist', name: 'Alpha' }
    // The link's own, not the header's.
    expect(await menuOf(within(hero).getByRole('link', { name: 'Alpha' }))).toEqual([ENTITY, alpha])
    const details = screen.getByRole('tabpanel', { name: 'Details' })
    expect(await menuOf(await within(details).findByRole('link', { name: 'Alpha' }))).toEqual([ENTITY, alpha])
    expect(await menuOf(within(details).getByRole('link', { name: 'Ace' }))).toEqual([ALBUM, ACE_ENTITY])
    // A whole Artist Tag: the core finds the Artist, as the link's page does.
    const bar = screen.getByRole('contentinfo', { name: 'Player' })
    expect(await menuOf(within(bar).getByRole('link', { name: 'Alpha, Beta' }))).toEqual([
      ENTITY,
      { kind: 'artist', name: 'Alpha, Beta' },
    ])
  })

  it('is on search results, in the drop-down and on the results page', async () => {
    await home()
    const box = screen.getByRole('searchbox', { name: 'Search' })
    await userEvent.type(box, 'a')
    const option = async (name: RegExp, group: string) =>
      within(await screen.findByRole('group', { name: group })).getByRole('option', { name })
    expect(await menuOf(await option(/Ace/, 'Albums'))).toEqual([ALBUM, ACE_ENTITY])
    expect(screen.queryByRole('listbox')).toBeNull()

    await userEvent.type(box, 'l')
    fireEvent.contextMenu(await option(/First/, 'Songs'))
    expect(items(screen.getByRole('menu'))).toEqual(SONG)

    await userEvent.type(box, '{Enter}')
    const chip = await within(await screen.findByRole('region', { name: 'Artists' })).findByRole('link', { name: 'Alpha' })
    expect(await menuOf(chip)).toEqual([ENTITY, { kind: 'artist', name: 'Alpha' }])
  })

  it('opens from the keyboard on a picked search result', async () => {
    await home()
    const box = screen.getByRole('searchbox', { name: 'Search' })
    await userEvent.type(box, 'a')
    await screen.findByRole('listbox')
    await userEvent.keyboard('{Shift>}{F10}{/Shift}')
    expect(screen.queryByRole('menu')).toBeNull()
    await userEvent.keyboard('{ArrowDown}{ContextMenu}')
    expect(screen.getByRole('menu', { name: 'Alpha' })).toBeInTheDocument()
    await userEvent.keyboard('{Escape}')
    expect(box).toHaveFocus()
    expect(screen.queryByRole('listbox')).toBeNull()
  })

  it('queues its Songs next or last, and shuffles', async () => {
    const ace = await home()
    const source = { kind: 'album', key: 'album key' }
    fireEvent.contextMenu(ace)
    await choose('Play next')
    expect(await screen.findByText('Playing 3 songs next')).toBeInTheDocument()
    expect(calls('browse_play_next')).toEqual([{ source }])
    fireEvent.contextMenu(ace)
    await choose('Add to queue')
    expect(await screen.findByText('Added 3 songs to the queue')).toBeInTheDocument()
    expect(calls('browse_add_to_queue')).toEqual([{ source }])
    fireEvent.contextMenu(ace)
    await choose('Shuffle play')
    await waitFor(() => expect(calls('browse_play')).toEqual([{ source, start: 0, shuffle: true }]))
  })

  it('looks its Songs up only when they are needed', async () => {
    fireEvent.contextMenu(await home())
    expect(calls('browse_resolve')).toEqual([])
    expect(calls('browse_song_ids')).toEqual([])
    await choose('Add to playlist…')
    expect(await screen.findByRole('dialog', { name: 'Add to playlist' })).toHaveTextContent('Add 3 songs to playlist')
    expect(calls('browse_song_ids')).toHaveLength(1)
  })

  it('opens an Album’s Artist and its editor', async () => {
    const ace = await home()
    fireEvent.contextMenu(ace)
    await choose('Edit album…')
    await waitFor(() => expect(calls('tags_editor_view')).toEqual([{ songs: ['a1', 'a2', 'a3'] }]))
    act(closeDialog)
    fireEvent.contextMenu(ace)
    await choose('Go to artist')
    await waitFor(() => expect(screen.getByRole('heading', { level: 1, name: 'Alpha' })).toBeInTheDocument())
  })

  it('says so when nothing is on it any more', async () => {
    resolve = () => null
    const ace = await home()
    fireEvent.contextMenu(ace)
    await choose('Play')
    expect(await screen.findByText('Ace has no songs in your library any more')).toBeInTheDocument()
    fireEvent.contextMenu(ace)
    await choose('Info')
    expect(await screen.findByRole('alert')).toHaveTextContent('No songs in your library have this album any more.')
  })

  it('shows Info from the Library Database alone', async () => {
    const ace = await home()
    invoke.mockClear()
    fireEvent.contextMenu(ace)
    await choose('Info')
    const dialog = await screen.findByRole('dialog', { name: 'Ace' })
    await within(dialog).findByText('Total length')
    const facts = Object.fromEntries(
      within(dialog)
        .getAllByRole('term')
        .map((dt) => [dt.textContent, dt.nextElementSibling!.textContent]),
    )
    const added = new Date(INFO.firstAddedAt).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' })
    expect(facts).toEqual({
      Songs: (1200).toLocaleString(),
      'Total length': '1:02:05',
      Years: '1999 – 2003',
      Genres: 'House, Techno and 3 more',
      Style: 'Deep House',
      'Play count': '7',
      'Last played': 'Never',
      'Date added': added,
      'File formats': `FLAC (${(1100).toLocaleString()}), MP3 (100)`,
      Folder: 'Alpha/Ace',
    })
    const asked = new Set(invoke.mock.calls.map(([cmd]) => cmd))
    asked.delete('library_status')
    expect([...asked]).toEqual(['browse_resolve', 'browse_info'])
    expect(within(dialog).getByRole('button', { name: 'Close' })).toHaveFocus()
    await userEvent.keyboard('{Escape}')
    expect(screen.queryByRole('dialog')).toBeNull()
  })
})

describe('the Song menu', () => {
  it('has every action, Play first, playing the page from that Song', async () => {
    await openAlbum()
    fireEvent.contextMenu(screen.getByRole('cell', { name: 'Second' }))
    expect(items(screen.getByRole('menu'))).toEqual(SONG)
    await choose('Play')
    expect(calls('browse_play')).toEqual([{ source: { kind: 'album', key: ACE.key }, start: 1, shuffle: false }])
  })

  it('keeps a selection when a link in a row is right-clicked, and acts on all of it', async () => {
    await openAlbum()
    await userEvent.click(screen.getByRole('cell', { name: 'First' }))
    fireEvent.click(screen.getByRole('cell', { name: 'Second' }), { metaKey: true })
    fireEvent.contextMenu(screen.getByRole('link', { name: 'Alpha, Beta' }))
    const menus = screen.getAllByRole('menu')
    expect(menus).toHaveLength(1)
    // Nothing that needs one Song.
    expect(items(menus[0])).toEqual([
      'Play',
      'Play next',
      'Add to queue',
      'Add to playlist…',
      'Edit tags…',
      'Look up online…',
      'Add to housekeeping crate…',
    ])
    expect(screen.getAllByRole('row', { selected: true })).toHaveLength(2)
    await choose('Play')
    expect(calls('queue_play')).toEqual([{ songs: ['a1', 'a2'], start: 0, source: { kind: 'songs' } }])
  })

  it('goes to the Song’s Artist and to it in Files', async () => {
    await openAlbum()
    fireEvent.contextMenu(screen.getByRole('cell', { name: 'First' }))
    // Its first Artist, by name; the row has the whole Tag.
    await choose('Go to artist')
    await waitFor(() => expect(screen.getByRole('heading', { level: 1, name: 'Alpha' })).toBeInTheDocument())
    await userEvent.click(screen.getByRole('button', { name: 'Back' }))
    fireEvent.contextMenu(await screen.findByRole('cell', { name: 'First' }))
    await choose('Show in Files')
    await waitFor(() => expect(screen.getByRole('heading', { level: 1, name: 'Files' })).toBeInTheDocument())
    expect(calls('file_position')).toEqual([{ song: 'a1' }])
  })

  it('goes to the Song’s Album, with the Song highlighted', async () => {
    await home()
    await openTab('Styles')
    await userEvent.click(await screen.findByRole('link', { name: /Deep House/ }))
    fireEvent.contextMenu(await screen.findByRole('cell', { name: 'First' }))
    await choose('Go to album')
    expect(await screen.findByRole('row', { selected: true })).toHaveTextContent('First')
    expect(screen.getByRole('heading', { level: 1, name: 'Ace' })).toBeInTheDocument()
  })

  it('turns off what a Missing Song on no Album or Artist can’t do', async () => {
    await openAlbum()
    fireEvent.contextMenu(screen.getByRole('cell', { name: /Third/ }))
    for (const off of ['Play', 'Go to album', 'Go to artist', 'Show in file manager']) expect(item(off)).toBeDisabled()
    for (const on of ['Play next', 'Show song details', 'Show in Files']) expect(item(on)).toBeEnabled()
    // The keyboard skips them.
    expect(item('Play next')).toHaveFocus()
    await userEvent.keyboard('{ArrowDown}{ArrowDown}{ArrowDown}')
    expect(item('Show song details')).toHaveFocus()
  })

  it('shows the file in the OS file manager, by its own name, and says when it is gone', async () => {
    const agent = vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')
    const answer = invoke.getMockImplementation()!
    invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
      if (cmd === 'reveal_song') throw 'its file can no longer be found'
      return answer(cmd, args)
    })
    await openAlbum()
    fireEvent.contextMenu(screen.getByRole('cell', { name: 'First' }))
    await choose('Show in Finder')
    expect(calls('reveal_song')).toEqual([{ id: 'a1' }])
    expect(await screen.findByText('Couldn\'t show “First” in Finder: its file can no longer be found')).toBeInTheDocument()
    agent.mockRestore()

    expect(fileManager('Mozilla/5.0 (Windows NT 10.0; Win64; x64)')).toBe('Explorer')
    expect(fileManager('Mozilla/5.0 (X11; Linux x86_64)')).toBe('file manager')
  })

  it('is on a Song’s page header, playing just that Song', async () => {
    await openAlbum()
    fireEvent.contextMenu(screen.getByRole('cell', { name: 'First' }))
    await choose('Show song details')
    await waitFor(() => expect(screen.getByRole('heading', { level: 1, name: 'First' })).toBeInTheDocument())
    fireEvent.contextMenu(screen.getByRole('heading', { level: 1, name: 'First' }))
    await choose('Play')
    expect(calls('queue_play')).toEqual([{ songs: ['a1'], start: 0, source: { kind: 'songs' } }])
  })
})

describe('the Queue and the playing Song', () => {
  const entry = (id: string, song: string) => ({ id, song, artist: null, origin: { type: 'user' as const } })
  beforeEach(() => {
    // The same Song twice, and one no longer in the Library.
    queue = {
      ...queue,
      entries: [entry('e1', 'a1'), entry('e2', 'a2'), entry('e3', 'a1'), entry('e4', 'x')],
      currentIndex: 0,
      status: 'playing',
      current: FIRST,
    }
  })

  it('plays and removes the entry, not the Song', async () => {
    render(<App />)
    await userEvent.click(await screen.findByRole('tab', { name: 'Queue: 4 songs' }))
    const list = screen.getByRole('list', { name: 'Queue' })
    await within(list).findByText('Second')
    const rows = within(list).getAllByRole('listitem')

    fireEvent.contextMenu(within(rows[2]).getByText('First'))
    expect(items(screen.getByRole('menu'))).toEqual([...SONG, 'Remove from queue'])
    await choose('Play')
    expect(calls('queue_jump_to')).toEqual([{ entry: 'e3' }])
    expect(calls('queue_play')).toEqual([])
    fireEvent.contextMenu(rows[2])
    await choose('Remove from queue')
    expect(calls('queue_remove')).toEqual([{ entry: 'e3' }])

    // Already playing: nothing to jump to.
    fireEvent.contextMenu(rows[0])
    expect(item('Play')).toBeDisabled()
    await userEvent.keyboard('{Escape}')
    // Gone from the Library: it can only be removed.
    fireEvent.contextMenu(rows[3])
    const enabled = within(screen.getByRole('menu')).getAllByRole('menuitem').filter((i) => !(i as HTMLButtonElement).disabled)
    expect(enabled.map((i) => i.textContent)).toEqual(['Remove from queue'])
  })

  it('leaves Play and Play next out for the playing Song', async () => {
    render(<App />)
    const playing = SONG.filter((i) => i !== 'Play' && i !== 'Play next')
    const bar = screen.getByRole('contentinfo', { name: 'Player' })
    fireEvent.contextMenu(await within(bar).findByRole('button', { name: 'First' }))
    expect(items(screen.getByRole('menu'))).toEqual(playing)
    await userEvent.keyboard('{Escape}')
    fireEvent.contextMenu(within(screen.getByRole('tabpanel', { name: 'Details' })).getByRole('link', { name: 'First' }))
    expect(items(screen.getByRole('menu'))).toEqual(playing)
  })
})

describe('a read-only Library', () => {
  it('turns off edits, and only those', async () => {
    status = { ...OPEN, readOnly: { reason: 'openElsewhere', deviceName: 'Laptop' } }
    const disabled = () =>
      within(screen.getByRole('menu'))
        .getAllByRole('menuitem')
        .filter((i) => (i as HTMLButtonElement).disabled)
        .map((i) => i.textContent)
    await openAlbum()
    fireEvent.contextMenu(screen.getByRole('heading', { level: 1, name: 'Ace' }))
    await waitFor(() => expect(disabled()).toEqual(['Add to playlist…', 'Edit album…', 'Look up online…']))
    await userEvent.keyboard('{Escape}')
    fireEvent.contextMenu(screen.getByRole('cell', { name: 'First' }))
    await waitFor(() =>
      expect(disabled()).toEqual(['Add to playlist…', 'Edit tags…', 'Look up online…', 'Add to housekeeping crate…']),
    )
  })
})

describe('opening and closing', () => {
  it('opens from the keyboard on whatever has the focus, and gives the focus back', async () => {
    const ace = await home()
    for (const keys of ['{Shift>}{F10}{/Shift}', '{ContextMenu}']) {
      ace.focus()
      await userEvent.keyboard(keys)
      expect(items(screen.getByRole('menu', { name: 'Ace' }))).toEqual(ALBUM)
      expect(item('Play')).toHaveFocus()
      // Again, with the menu open: still one menu.
      await userEvent.keyboard(keys)
      expect(screen.getAllByRole('menu')).toHaveLength(1)
      await userEvent.keyboard('{Escape}')
      expect(screen.queryByRole('menu')).toBeNull()
      expect(ace).toHaveFocus()
    }
  })

  it('opens the Song’s menu from a link focused in its row', async () => {
    await openAlbum()
    screen.getByRole('link', { name: 'Alpha, Beta' }).focus()
    await userEvent.keyboard('{Shift>}{F10}{/Shift}')
    expect(items(screen.getByRole('menu', { name: 'Songs' }))).toEqual(SONG)
  })

  it('stays inside the window for its real size', () => {
    const size = (name: 'offsetHeight' | 'offsetWidth', value: number) =>
      vi.spyOn(HTMLElement.prototype, name, 'get').mockReturnValue(value)
    const spies = [size('offsetHeight', 500), size('offsetWidth', 240)]
    const show = (x: number, y: number) => {
      const { unmount } = render(
        <Menu at={{ x, y }} label="Test" onClose={() => {}}>
          <MenuItem onSelect={() => {}}>One</MenuItem>
        </Menu>,
      )
      const { left, top } = screen.getByRole('menu').style
      unmount()
      return [left, top]
    }
    const { innerWidth: w, innerHeight: h } = window
    expect(show(100, 50)).toEqual(['100px', '50px'])
    expect(show(w - 5, h - 5)).toEqual([`${w - 248}px`, `${h - 508}px`])
    // Taller than the window: from the top, and it scrolls.
    spies[0].mockReturnValue(h + 100)
    expect(show(100, 300)).toEqual(['100px', '8px'])
    spies.forEach((s) => s.mockRestore())
  })
})
