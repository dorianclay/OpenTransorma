import { render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { AlbumView } from '../browse/api'
import { PlayerArtwork } from './PlayerArtwork'
import { songRow } from './testing'

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => {} }))

/** Song id → the bytes of its embedded artwork (none when absent). */
let artwork: Record<string, number[]>
const createObjectURL = vi.fn((blob: Blob) => `blob:${blob.size}`)

function albumOf(cover: string | null): AlbumView {
  return {
    key: 'alpha\u001face',
    title: 'Ace',
    albumArtist: 'Alpha',
    isCompilation: false,
    year: null,
    durationMs: 0,
    cover,
    songs: [],
  }
}

beforeEach(() => {
  artwork = {}
  invoke.mockReset()
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    switch (cmd) {
      case 'song_artwork':
        return new Uint8Array(artwork[args!.id as string] ?? []).buffer
      case 'song_details': {
        const id = args!.id as string
        const album = id.startsWith('loose') ? null : { title: 'Ace', albumArtist: 'Alpha' }
        return { song: songRow(id, id), artists: [], album, genres: [], styles: [], tags: [] }
      }
      case 'album_view':
        return albumOf(`${args!.title}-cover`)
    }
  })
  vi.stubGlobal('URL', Object.assign(URL, { createObjectURL, revokeObjectURL: vi.fn() }))
})

afterEach(() => vi.unstubAllGlobals())

const image = (container: HTMLElement) => container.querySelector('.player-art img')

describe('The player bar artwork', () => {
  it("shows the Song's own artwork, and opens the Song when clicked", async () => {
    artwork = { own1: [1, 2, 3] }
    const onOpen = vi.fn()
    const { container } = render(<PlayerArtwork song={songRow('own1', 'One')} onOpen={onOpen} />)
    await waitFor(() => expect(image(container)).toHaveAttribute('src', 'blob:3'))
    // Its own was found: the Album isn't looked up.
    expect(invoke).not.toHaveBeenCalledWith('album_view', expect.anything())

    await userEvent.click(container.querySelector('.player-art')!)
    expect(onOpen).toHaveBeenCalledTimes(1)
  })

  it("falls back to its Album's cover when its file has none", async () => {
    artwork = { 'Ace-cover': [1, 2, 3, 4, 5] }
    const { container } = render(<PlayerArtwork song={songRow('bare1', 'Bare')} onOpen={() => {}} />)
    await waitFor(() => expect(image(container)).toHaveAttribute('src', 'blob:5'))
    expect(invoke).toHaveBeenCalledWith('album_view', { artist: 'Alpha', title: 'Ace' })
  })

  it('shows a placeholder when neither has artwork, and stays out of the keyboard order', async () => {
    const { container } = render(<PlayerArtwork song={songRow('loose1', 'Loose')} onOpen={() => {}} />)
    await waitFor(() => expect(invoke).toHaveBeenCalledWith('song_details', { id: 'loose1' }))
    expect(image(container)).toBeNull()
    expect(container.querySelector('.player-art-none')).not.toBeNull()
    const button = container.querySelector('.player-art')!
    expect(button).toHaveAttribute('tabindex', '-1')
    expect(button).toHaveAttribute('aria-hidden', 'true')
    expect(screen.queryByRole('button')).toBeNull()
  })
})
