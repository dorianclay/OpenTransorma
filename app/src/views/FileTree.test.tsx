import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { LibraryStatus, SongRow } from '../api'
import type { Library } from '../library'
import type { Player } from '../player'
import { RouterProvider } from '../router'
import { FilesPage } from './FilesPage'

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

const song = (id: string, relPath: string, over: Partial<SongRow> = {}): SongRow => ({
  id,
  relPath,
  title: `Title ${id}`,
  artist: null,
  album: null,
  durationMs: 60_000,
  status: 'present',
  cloudOnly: false,
  tagsState: 'read',
  ...over,
})

let songs: SongRow[]

/** The Library Database's answers for the Files tree, over `songs`, as the core gives them. */
function listing(folder: string) {
  const prefix = folder ? `${folder}/` : ''
  const inside = songs.filter((s) => s.relPath.startsWith(prefix)).map((s) => s.relPath.slice(prefix.length))
  const counts = new Map<string, number>()
  for (const rest of inside) {
    const cut = rest.indexOf('/')
    if (cut > 0) counts.set(rest.slice(0, cut), (counts.get(rest.slice(0, cut)) ?? 0) + 1)
  }
  return {
    rootName: 'music',
    count: inside.length,
    subfolders: [...counts].sort(([a], [b]) => a.localeCompare(b)).map(([name, n]) => ({ name, songs: n })),
    files: inside.filter((r) => !r.includes('/')).length,
  }
}
const filesIn = (folder: string) =>
  songs
    .filter((s) => s.relPath.lastIndexOf('/') === (folder ? folder.length : -1) && s.relPath.startsWith(folder))
    .sort((a, b) => (a.relPath < b.relPath ? -1 : 1))

const OPEN: LibraryStatus = {
  state: 'open',
  libraryId: 'lib-1',
  rootFolder: '/music',
  readOnly: null,
  divergence: null,
  activity: { kind: 'idle' },
}
const library = { status: OPEN, progress: null, error: null, rescan: vi.fn(), chooseRootFolder: vi.fn() } as unknown as Library
let player: Player

beforeEach(() => {
  invoke.mockReset()
  listeners.clear()
  songs = [
    song('l1', 'Jazz/Live/l1.flac'),
    song('j2', 'Jazz/j2.flac'),
    song('j1', 'Jazz/j1.flac'),
    song('r1', 'Rock/r1.flac'),
    song('a', 'a.flac', { artist: 'The Artists' }),
    song('b', 'b.mp3', { title: null, cloudOnly: true, tagsState: 'pending' }),
  ]
  player = { nowPlaying: null, playFolder: vi.fn(async () => {}) } as unknown as Player
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    switch (cmd) {
      case 'library_status':
        return OPEN
      case 'folder_listing':
        return listing(args!.folder as string)
      case 'folder_page': {
        const offset = args!.offset as number
        return filesIn(args!.folder as string).slice(offset, offset + (args!.limit as number))
      }
      case 'file_position': {
        const found = songs.find((s) => s.id === args!.song)
        if (!found) return null
        const folder = found.relPath.includes('/') ? found.relPath.slice(0, found.relPath.lastIndexOf('/')) : ''
        return { folder, index: filesIn(folder).indexOf(found) }
      }
    }
  })
})

function files(props: { folder?: string; song?: string } = {}) {
  return render(
    <RouterProvider>
      <FilesPage library={library} player={player} {...props} />
    </RouterProvider>,
  )
}

const tree = () => screen.getByRole('treegrid', { name: 'Files' })
const folderRow = (name: string) => within(tree()).getByRole('row', { name: new RegExp(`^${name} \\d+ songs?$`) })
const songRow = (title: string) => within(tree()).getByRole('row', { name: new RegExp(`^${title}`) })
const pagesAsked = () => invoke.mock.calls.filter(([c]) => c === 'folder_page').map(([, a]) => a.folder)

describe('Files tree', () => {
  it('starts with the root folder collapsed, showing its song count, and loads nothing else', async () => {
    files()
    const root = await screen.findByRole('row', { name: 'music 6 songs' })
    expect(root).toHaveAttribute('aria-expanded', 'false')
    expect(root).toHaveAttribute('aria-level', '1')
    expect(within(tree()).getAllByRole('row')).toHaveLength(2) // the header and the root folder
    expect(invoke).toHaveBeenCalledWith('folder_listing', { folder: '' })
    expect(pagesAsked()).toEqual([])
  })

  it('expands a folder to its subfolders, then its songs, indented, loading each folder only when opened', async () => {
    files()
    await userEvent.click(await screen.findByRole('row', { name: 'music 6 songs' }))

    expect(await within(await screen.findByRole('treegrid')).findByRole('gridcell', { name: /^Title a/ })).toBeInTheDocument()
    expect(folderRow('music')).toHaveAttribute('aria-expanded', 'true')
    const names = within(tree())
      .getAllByRole('row')
      .slice(1)
      .map((r) => r.getAttribute('aria-level') + ' ' + r.textContent)
    expect(names).toEqual([
      '1 music 6 songs',
      '2 Jazz 3 songs',
      '2 Rock 1 song',
      '2 Title aThe Artists1:00a.flac',
      '2 b.mp3Cloud-only1:00b.mp3',
    ])
    expect(pagesAsked()).toEqual([''])

    await userEvent.click(folderRow('Jazz'))
    expect(await within(await screen.findByRole('treegrid')).findByRole('gridcell', { name: /^Title j1/ })).toBeInTheDocument()
    expect(folderRow('Live')).toHaveAttribute('aria-level', '3')
    expect(songRow('Title j1')).toHaveAttribute('aria-level', '3')
    expect(pagesAsked()).toEqual(['', 'Jazz'])

    await userEvent.click(folderRow('Jazz'))
    expect(within(tree()).queryByRole('gridcell', { name: /^Title j1/ })).not.toBeInTheDocument()
    expect(folderRow('Jazz')).toHaveAttribute('aria-expanded', 'false')

    // A double-click toggles a folder once, not open and shut again.
    await userEvent.dblClick(folderRow('Jazz'))
    expect(folderRow('Jazz')).toHaveAttribute('aria-expanded', 'true')
  })

  it('remembers expanded folders on this device', async () => {
    const first = files()
    await userEvent.click(await screen.findByRole('row', { name: 'music 6 songs' }))
    await userEvent.click(await screen.findByRole('row', { name: 'Rock 1 song' }))
    expect(await within(await screen.findByRole('treegrid')).findByRole('gridcell', { name: /^Title r1/ })).toBeInTheDocument()
    first.unmount()

    files()
    expect(await within(await screen.findByRole('treegrid')).findByRole('gridcell', { name: /^Title r1/ })).toBeInTheDocument()
    expect(JSON.parse(localStorage.getItem('files.expanded')!)).toEqual({ 'lib-1': ['', 'Rock'] })
  })

  it('reads only the pages of songs in view, even in a folder of thousands', async () => {
    songs = Array.from({ length: 5000 }, (_, i) => song(`s${i}`, `Big/${String(i).padStart(5, '0')}.flac`))
    localStorage.setItem('files.expanded', JSON.stringify({ 'lib-1': ['', 'Big'] }))
    files()
    expect(await within(await screen.findByRole('treegrid')).findByRole('gridcell', { name: 'Title s0' })).toBeInTheDocument()
    expect(tree()).toHaveAttribute('aria-rowcount', String(1 + 2 + 5000))
    expect(within(tree()).getAllByRole('row').length).toBeLessThan(50)
    expect(invoke.mock.calls.filter(([c]) => c === 'folder_page')).toEqual([
      ['folder_page', { folder: 'Big', offset: 0, limit: 200 }],
    ])
  })

  it('moves with the arrow keys: Right expands and goes in, Left collapses and goes up, Space selects, Enter plays', async () => {
    files()
    const root = await screen.findByRole('row', { name: 'music 6 songs' })
    root.focus()

    await userEvent.keyboard('{ArrowRight}')
    expect(await screen.findByRole('row', { name: 'Jazz 3 songs' })).toBeInTheDocument()
    expect(root).toHaveFocus()
    await userEvent.keyboard('{ArrowRight}')
    await waitFor(() => expect(folderRow('Jazz')).toHaveFocus())
    await userEvent.keyboard('{ArrowRight}')
    expect(await screen.findByRole('row', { name: 'Live 1 song' })).toBeInTheDocument()
    await userEvent.keyboard('{ArrowRight}')
    await waitFor(() => expect(folderRow('Live')).toHaveFocus())
    await userEvent.keyboard('{ArrowDown}')
    await waitFor(() => expect(songRow('Title j1')).toHaveFocus())

    // Left from a song goes to its folder; from an expanded folder, collapses it.
    await userEvent.keyboard('{ArrowLeft}')
    await waitFor(() => expect(folderRow('Jazz')).toHaveFocus())
    await userEvent.keyboard('{ArrowLeft}')
    expect(folderRow('Jazz')).toHaveAttribute('aria-expanded', 'false')
    await userEvent.keyboard('{ArrowLeft}')
    await waitFor(() => expect(root).toHaveFocus())

    // Space on a song selects it; Enter plays its folder from there; Enter on a folder toggles it.
    songRow('Title a').focus()
    await userEvent.keyboard(' ')
    expect(songRow('Title a')).toHaveAttribute('aria-selected', 'true')
    expect(player.playFolder).not.toHaveBeenCalled()
    await userEvent.keyboard('{Enter}')
    expect(player.playFolder).toHaveBeenCalledWith('', 0, expect.objectContaining({ id: 'a' }))
    root.focus()
    await userEvent.keyboard('{Enter}')
    expect(root).toHaveAttribute('aria-expanded', 'false')
  })

  it('selects a clicked song, plays a double-clicked one from its folder, and selects with Cmd/Ctrl- and Shift-click for the row menu', async () => {
    localStorage.setItem('files.expanded', JSON.stringify({ 'lib-1': ['', 'Jazz'] }))
    files()
    const j2 = await within(await screen.findByRole('treegrid')).findByRole('gridcell', { name: /^Title j2/ })
    await userEvent.click(j2)
    expect(songRow('Title j2')).toHaveAttribute('aria-selected', 'true')
    expect(player.playFolder).not.toHaveBeenCalled()
    await userEvent.dblClick(j2)
    expect(player.playFolder).toHaveBeenCalledWith('Jazz', 1, expect.objectContaining({ id: 'j2' }))
    expect(songRow('Title j2')).toHaveAttribute('aria-selected', 'true')

    fireEvent.click(songRow('Title a'), { shiftKey: true })
    fireEvent.click(songRow('Title j1'), { metaKey: true })
    expect(player.playFolder).toHaveBeenCalledTimes(1)
    for (const title of ['Title j1', 'Title j2', 'Title a']) expect(songRow(title)).toHaveAttribute('aria-selected', 'true')
    expect(folderRow('Rock')).not.toHaveAttribute('aria-selected')

    fireEvent.contextMenu(songRow('Title a'))
    const menu = screen.getByRole('menu', { name: 'Songs' })
    expect(within(menu).getByRole('menuitem', { name: 'Play next' })).toBeInTheDocument()
    expect(within(menu).queryByRole('menuitem', { name: 'Show song details' })).not.toBeInTheDocument()
    invoke.mockClear()
    await userEvent.click(within(menu).getByRole('menuitem', { name: 'Add to queue' }))
    // In the order shown: Jazz's songs, then the root folder's.
    expect(invoke).toHaveBeenCalledWith('queue_add', expect.objectContaining({ songs: ['j1', 'j2', 'a'] }))
  })

  it('opens one song’s menu from the keyboard, with its details', async () => {
    localStorage.setItem('files.expanded', JSON.stringify({ 'lib-1': [''] }))
    files()
    ;(await within(await screen.findByRole('treegrid')).findByRole('row', { name: /^Title a/ })).focus()
    await userEvent.keyboard('{Shift>}{F10}{/Shift}')
    const menu = screen.getByRole('menu', { name: 'Songs' })
    expect(within(menu).getByRole('menuitem', { name: 'Show song details' })).toBeInTheDocument()
    // Play does what a double-click does.
    await userEvent.click(within(menu).getByRole('menuitem', { name: 'Play' }))
    expect(player.playFolder).toHaveBeenCalledWith('', 0, expect.objectContaining({ id: 'a' }))
  })

  it('shows a song: expands its folders, then selects and focuses its row', async () => {
    files({ song: 'l1' })
    const row = await within(await screen.findByRole('treegrid')).findByRole('row', { name: /^Title l1/ })
    expect(row).toHaveAttribute('aria-selected', 'true')
    await waitFor(() => expect(row).toHaveFocus())
    expect(JSON.parse(localStorage.getItem('files.expanded')!)['lib-1']).toEqual(['', 'Jazz', 'Jazz/Live'])
  })

  it('shows a folder from a jump-link', async () => {
    files({ folder: 'Jazz' })
    expect(await within(await screen.findByRole('treegrid')).findByRole('gridcell', { name: /^Title j1/ })).toBeInTheDocument()
    await waitFor(() => expect(folderRow('Jazz')).toHaveFocus())
  })

  it('reads the tree again when songs change, keeping it expanded', async () => {
    localStorage.setItem('files.expanded', JSON.stringify({ 'lib-1': ['', 'Jazz'] }))
    files()
    expect(await within(await screen.findByRole('treegrid')).findByRole('gridcell', { name: /^Title j1/ })).toBeInTheDocument()

    songs = songs.map((s) => (s.id === 'j1' ? { ...s, title: 'Renamed' } : s))
    songs.push(song('j3', 'Jazz/j3.flac'))
    act(() => listeners.get('songs-changed')?.forEach((h) => h({ payload: null })))

    expect(await within(await screen.findByRole('treegrid')).findByRole('gridcell', { name: /^Renamed/ })).toBeInTheDocument()
    expect(await screen.findByRole('row', { name: 'Jazz 4 songs' })).toHaveAttribute('aria-expanded', 'true')
    expect(within(tree()).getByRole('gridcell', { name: /^Title j3/ })).toBeInTheDocument()
  })
})
