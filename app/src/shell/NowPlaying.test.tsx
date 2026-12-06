import { act, fireEvent, render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { useState } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { SongDetails } from '../api'
import type { Player } from '../player'
import { RouterProvider } from '../router'
import { useRouter } from '../routes'
import { NowPlayingSidebar } from './NowPlaying'
import type { RightTab } from './rightSidebar'
import { queueTabLabel } from './rightSidebar'
import { entry, fakePlayer, songRow } from './testing'

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => {} }))

const current = songRow('s1', 'Von dutch', { relPath: 'Pop/Brat/03 Von dutch.flac', artist: 'Charli xcx' })

const DETAILS: SongDetails = {
  song: current,
  artists: ['Charli xcx', 'Billie Eilish'],
  album: { title: 'Brat', albumArtist: 'Charli xcx' },
  genres: ['Pop'],
  styles: ['Hyperpop'],
  tags: [
    { field: 'ARTIST', values: ['Charli xcx, Billie Eilish'] },
    { field: 'TITLE', values: ['Von dutch'] },
  ],
}

let artwork: ArrayBuffer
const createObjectURL = vi.fn(() => 'blob:cover')
const revokeObjectURL = vi.fn()

beforeEach(() => {
  artwork = new ArrayBuffer(0)
  invoke.mockReset()
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    switch (cmd) {
      case 'song_details':
        return args!.id === 's1' ? DETAILS : null
      case 'song_artwork':
        return artwork
      case 'songs_by_id':
        return (args!.ids as string[]).filter((id) => id !== 's9').map((id) => songRow(id, `Song ${id}`))
      // The Queue's Save as Playlist button asks whether the Library can be changed.
      case 'library_status':
        return { state: 'noLibrary' }
    }
  })
  vi.stubGlobal('URL', Object.assign(URL, { createObjectURL, revokeObjectURL }))
})

afterEach(() => vi.unstubAllGlobals())

/** Shows where jump-links lead. */
function Where() {
  const { route } = useRouter()
  return <output aria-label="Route">{JSON.stringify(route)}</output>
}

/** The sidebar with its tab kept in state, as the app keeps it. */
function Sidebar({ player, tab: initial }: { player: Player; tab: RightTab }) {
  const [tab, setTab] = useState(initial)
  return <NowPlayingSidebar player={player} open tab={tab} onTab={setTab} />
}

function show(player: Player, tab: RightTab = 'details') {
  return render(
    <RouterProvider>
      <Sidebar player={player} tab={tab} />
      <Where />
    </RouterProvider>,
  )
}

const route = () => JSON.parse(screen.getByRole('status', { name: 'Route' }).textContent!)
const nowPlaying = () => screen.getByRole('tabpanel', { name: 'Details' })
const queueList = () => screen.getByRole('list', { name: 'Queue' })
const rows = () => within(queueList()).getAllByRole('listitem')

describe('Now playing', () => {
  it('shows the artwork, the Song, and jump-links to its Artists, Album, Genre, Style and folder', async () => {
    artwork = new Uint8Array([1, 2, 3]).buffer
    show(fakePlayer({ entries: [entry(1)], current }))
    const panel = nowPlaying()

    expect(await within(panel).findByRole('img', { name: 'Artwork of Von dutch' })).toHaveAttribute('src', 'blob:cover')
    expect(within(panel).getAllByText('Von dutch')[0]).toHaveClass('np-title')
    expect(invoke).toHaveBeenCalledWith('song_details', { id: 's1' })

    await userEvent.click(within(panel).getByRole('link', { name: 'Billie Eilish' }))
    expect(route()).toEqual({ view: 'artist', name: 'Billie Eilish' })
    await userEvent.click(within(panel).getByRole('link', { name: 'Brat' }))
    expect(route()).toEqual({ view: 'album', artist: 'Charli xcx', title: 'Brat' })
    await userEvent.click(within(panel).getByRole('link', { name: 'Pop' }))
    expect(route()).toEqual({ view: 'genre', name: 'Pop' })
    await userEvent.click(within(panel).getByRole('link', { name: 'Hyperpop' }))
    expect(route()).toEqual({ view: 'style', name: 'Hyperpop' })
    await userEvent.click(within(panel).getByRole('link', { name: 'Pop/Brat/03 Von dutch.flac' }))
    expect(route()).toEqual({ view: 'files', folder: 'Pop/Brat' })

    await userEvent.click(within(panel).getByText('Tag details'))
    expect(within(panel).getByText('Charli xcx, Billie Eilish')).toBeVisible()
  })

  it('shows a placeholder without artwork, and nothing when nothing plays', async () => {
    const { unmount } = show(fakePlayer({ entries: [entry(1)], current }))
    expect(await within(nowPlaying()).findByRole('link', { name: 'Brat' })).toBeInTheDocument()
    expect(within(nowPlaying()).queryByRole('img')).not.toBeInTheDocument()
    expect(createObjectURL).not.toHaveBeenCalled()
    unmount()

    show(fakePlayer())
    expect(within(nowPlaying()).getByText('Nothing playing.')).toBeInTheDocument()
  })
})

describe('Tabs', () => {
  it('counts the Songs in the Queue tab, singular for one and bare when empty', () => {
    expect(queueTabLabel(0)).toBe('Queue')
    expect(queueTabLabel(1)).toBe('Queue: 1 song')
    expect(queueTabLabel(12)).toBe('Queue: 12 songs')
    expect(queueTabLabel(1234)).toBe('Queue: 1,234 songs')
  })

  it('switches between Details and the Queue, by click or arrow key, drawing only the chosen one', async () => {
    show(fakePlayer({ entries: [entry(1), entry(2)], current }))
    const details = screen.getByRole('tab', { name: 'Details' })
    const queue = screen.getByRole('tab', { name: 'Queue: 2 songs' })
    expect(details).toHaveAttribute('aria-selected', 'true')
    expect(queue).toHaveAttribute('aria-selected', 'false')
    expect(screen.queryByRole('list', { name: 'Queue' })).not.toBeInTheDocument()

    await userEvent.click(queue)
    expect(queue).toHaveAttribute('aria-selected', 'true')
    expect(screen.getByRole('tabpanel', { name: 'Queue: 2 songs' })).toBeInTheDocument()
    expect(await within(queueList()).findByText('Song s1')).toBeInTheDocument()
    expect(screen.queryByRole('tabpanel', { name: 'Details' })).not.toBeInTheDocument()

    fireEvent.keyDown(queue, { key: 'ArrowLeft' })
    expect(details).toHaveAttribute('aria-selected', 'true')
    expect(details).toHaveFocus()
    expect(nowPlaying()).toBeInTheDocument()
  })

  it('says the queue is empty, with a bare Queue tab', () => {
    show(fakePlayer(), 'queue')
    expect(screen.getByRole('tab', { name: 'Queue' })).toHaveAttribute('aria-selected', 'true')
    expect(screen.getByText('The queue is empty.')).toBeInTheDocument()
  })
})

describe('Queue', () => {
  const four = () => [entry(1), entry(2), entry(3, { flag: 'missing' }), entry(9)]

  it('lists every entry by name, played ones greyed out above the current one', async () => {
    show(fakePlayer({ entries: four(), currentIndex: 1, current: songRow('s2', 'Song s2'), status: 'playing' }), 'queue')

    expect(await within(queueList()).findByText('Song s1')).toBeInTheDocument()
    expect(invoke).toHaveBeenCalledWith('songs_by_id', { ids: ['s1', 's2', 's3', 's9'] })
    const [first, second, third, fourth] = rows()
    expect(first).toHaveClass('played')
    expect(second).not.toHaveClass('played')
    expect(second).toHaveAttribute('aria-current', 'true')
    expect(third).toHaveTextContent('Song s3 (missing)')
    // Not in the Library any more.
    expect(fourth).toHaveTextContent('Unknown song')
    expect(screen.getByRole('tab', { name: 'Queue: 4 songs' })).toHaveAttribute('aria-selected', 'true')
    expect(screen.queryByText(/in the queue/i)).not.toBeInTheDocument()
  })

  it('plays a clicked entry, played or not, but leaves the playing one alone', async () => {
    const player = fakePlayer({ entries: four(), currentIndex: 1, status: 'playing' })
    show(player, 'queue')
    await within(queueList()).findByText('Song s1')

    await userEvent.click(within(queueList()).getByRole('button', { name: /^Song s1/ }))
    expect(player.jumpTo).toHaveBeenCalledWith('e1')
    await userEvent.click(within(queueList()).getByRole('button', { name: /^Song s2/ }))
    expect(player.jumpTo).toHaveBeenCalledTimes(1)
    await userEvent.click(within(queueList()).getByRole('button', { name: /^Song s3/ }))
    expect(player.jumpTo).toHaveBeenLastCalledWith('e3')
  })

  it('removes an entry', async () => {
    const player = fakePlayer({ entries: four() })
    show(player, 'queue')
    await userEvent.click(await screen.findByRole('button', { name: 'Remove Song s2 from the queue' }))
    expect(player.remove).toHaveBeenCalledWith('e2')
  })

  it('reorders by dragging an entry onto another', async () => {
    const player = fakePlayer({ entries: four() })
    show(player, 'queue')
    const grip = await screen.findByRole('button', { name: 'Move Song s1' })
    const target = rows()[2]
    const elementFromPoint = vi.fn(() => target)
    document.elementFromPoint = elementFromPoint

    fireEvent.pointerDown(grip, { button: 0 })
    expect(rows()[0]).toHaveClass('dragging')
    act(() => {
      window.dispatchEvent(new MouseEvent('pointermove', { clientX: 10, clientY: 120 }))
    })
    expect(target).toHaveClass('drop-after')
    act(() => {
      window.dispatchEvent(new MouseEvent('pointerup'))
    })

    expect(player.move).toHaveBeenCalledWith('e1', 2)
    expect(rows()[0]).not.toHaveClass('dragging')
  })

  it('cancels a drag with Escape, and a drop in place moves nothing', async () => {
    const player = fakePlayer({ entries: four() })
    show(player, 'queue')
    const grip = await screen.findByRole('button', { name: 'Move Song s2' })
    document.elementFromPoint = () => rows()[0]

    fireEvent.pointerDown(grip, { button: 0 })
    act(() => {
      window.dispatchEvent(new MouseEvent('pointermove'))
      window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
      window.dispatchEvent(new MouseEvent('pointerup'))
    })
    fireEvent.pointerDown(grip, { button: 0 })
    act(() => {
      window.dispatchEvent(new MouseEvent('pointerup'))
    })

    expect(player.move).not.toHaveBeenCalled()
  })

  it('moves an entry up and down from the keyboard', async () => {
    const player = fakePlayer({ entries: four() })
    show(player, 'queue')
    const grip = await screen.findByRole('button', { name: 'Move Song s2' })

    fireEvent.keyDown(grip, { key: 'ArrowDown' })
    expect(player.move).toHaveBeenLastCalledWith('e2', 2)
    fireEvent.keyDown(grip, { key: 'ArrowUp' })
    expect(player.move).toHaveBeenLastCalledWith('e2', 0)
    fireEvent.keyDown(await screen.findByRole('button', { name: 'Move Song s1' }), { key: 'ArrowUp' })
    expect(player.move).toHaveBeenCalledTimes(2)
  })
})
