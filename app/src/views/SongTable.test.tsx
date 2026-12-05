import { render, screen } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'
import type { SongEntry } from '../api'
import { RouterProvider } from '../router'
import { SongTable } from './SongTable'

function manySongs(n: number): SongEntry[] {
  return Array.from({ length: n }, (_, i) => ({
    path: `/music/Folder ${i % 100}/song-${i}.flac`,
    title: `Song ${i}`,
    artist: `Artist ${i % 500}`,
    cloudOnly: false,
  }))
}

describe('SongTable', () => {
  it('renders only the rows in view of a 100k-Song list, and reports the full size', () => {
    const songs = manySongs(100_000)
    render(
      <RouterProvider>
        <SongTable songs={songs} label="Songs" currentPath={null} onPlay={vi.fn()} />
      </RouterProvider>,
    )

    const table = screen.getByRole('table', { name: 'Songs' })
    expect(table).toHaveAttribute('aria-rowcount', '100001')
    const rows = screen.getAllByRole('row')
    // Header + an 800px viewport of 40px rows + overscan; never the whole list.
    expect(rows.length).toBeGreaterThan(10)
    expect(rows.length).toBeLessThan(50)
    expect(screen.getByRole('cell', { name: 'Song 0' })).toBeInTheDocument()
    expect(screen.queryByRole('cell', { name: 'Song 99999' })).not.toBeInTheDocument()
  })

  it('marks the Song now playing', () => {
    const songs = manySongs(3)
    render(
      <RouterProvider>
        <SongTable songs={songs} label="Songs" currentPath={songs[1].path} onPlay={vi.fn()} />
      </RouterProvider>,
    )
    const current = screen.getByRole('cell', { name: 'Song 1' }).parentElement
    expect(current).toHaveAttribute('aria-current', 'true')
  })
})
