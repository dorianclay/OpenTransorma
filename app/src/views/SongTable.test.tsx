import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'
import type { SongRow } from '../api'
import { RouterProvider } from '../router'
import { formatDuration } from '../format'
import { SongTable } from './SongTable'

function song(i: number, over: Partial<SongRow> = {}): SongRow {
  return {
    id: `id-${i}`,
    relPath: `Folder ${i % 100}/song-${i}.flac`,
    title: `Song ${i}`,
    artist: `Artist ${i % 500}`,
    album: `Album ${i % 50}`,
    durationMs: 185_000,
    status: 'present',
    cloudOnly: false,
    tagsState: 'read',
    ...over,
  }
}

function table(rowAt: (i: number) => SongRow | undefined, count: number, extra = {}) {
  return render(
    <RouterProvider>
      <SongTable count={count} rowAt={rowAt} label="Songs" currentId={null} onPlay={vi.fn()} {...extra} />
    </RouterProvider>,
  )
}

describe('SongTable', () => {
  it('renders only the rows in view of a 100k-Song list, and asks only for those', () => {
    const need = vi.fn()
    table(song, 100_000, { need })

    expect(screen.getByRole('table', { name: 'Songs' })).toHaveAttribute('aria-rowcount', '100001')
    const rows = screen.getAllByRole('row')
    // Header + an 800px viewport of 40px rows + overscan; never the whole list.
    expect(rows.length).toBeGreaterThan(10)
    expect(rows.length).toBeLessThan(50)
    expect(screen.getByRole('cell', { name: 'Song 0' })).toBeInTheDocument()
    expect(screen.queryByRole('cell', { name: 'Song 99999' })).not.toBeInTheDocument()
    const [start, end] = need.mock.lastCall!
    expect(start).toBe(0)
    expect(end).toBeLessThan(50)
  })

  it('shows placeholders for rows still loading', () => {
    table(() => undefined, 3)
    expect(screen.getAllByRole('cell', { name: '…' })).toHaveLength(3)
  })

  it('shows title, Artist, Album, time and file, and falls back to the file name', () => {
    const rows = [song(1), song(2, { title: null, tagsState: 'pending', durationMs: null, relPath: 'x/untitled.mp3' })]
    table((i) => rows[i], 2)
    expect(screen.getByRole('cell', { name: 'Album 1' })).toBeInTheDocument()
    expect(screen.getByRole('cell', { name: '3:05' })).toBeInTheDocument()
    expect(screen.getByRole('cell', { name: 'Folder 1/song-1.flac' })).toBeInTheDocument()
    expect(screen.getByRole('cell', { name: 'untitled.mp3' })).toBeInTheDocument()
  })

  it('marks Missing, unimportable and cloud-only Songs', () => {
    const rows = [song(1, { status: 'missing' }), song(2, { status: 'unimportable' }), song(3, { cloudOnly: true })]
    table((i) => rows[i], 3)
    expect(screen.getByText('(Missing)')).toBeInTheDocument()
    expect(screen.getByText('(Unimportable)')).toBeInTheDocument()
    expect(screen.getByText('(cloud-only)')).toBeInTheDocument()
  })

  it('marks the Song now playing and plays a clicked one with its position', async () => {
    const rows = [song(0), song(1), song(2)]
    const onPlay = vi.fn()
    table((i) => rows[i], 3, { currentId: 'id-1', onPlay })
    expect(screen.getByRole('cell', { name: 'Song 1' }).parentElement).toHaveAttribute('aria-current', 'true')

    await userEvent.click(screen.getByRole('cell', { name: 'Song 2' }))
    expect(onPlay).toHaveBeenCalledWith(2, rows[2])
  })
})

describe('formatDuration', () => {
  it('shows minutes and seconds, and hours when needed', () => {
    expect(formatDuration(null)).toBe('')
    expect(formatDuration(5_000)).toBe('0:05')
    expect(formatDuration(3_725_000)).toBe('1:02:05')
  })
})
