import { describe, expect, it } from 'vitest'
import { ancestors, layout, parentFolder, segmentAt, subfolder } from './folder'
import type { Listing } from './folder'

const root: Listing = {
  subfolders: [
    { name: 'Jazz', songs: 3 },
    { name: 'Rock', songs: 2 },
  ],
  files: 2,
}
const listings = new Map<string, Listing>([
  ['', root],
  ['Jazz', { subfolders: [{ name: 'Live', songs: 1 }], files: 2 }],
  ['Jazz/Live', { subfolders: [], files: 1 }],
])

describe('layout', () => {
  it('shows only the root folder while it is collapsed', () => {
    const { segments, count } = layout('Music', root, listings, new Set())
    expect(count).toBe(1)
    expect(segments).toEqual([
      { kind: 'folder', start: 0, path: '', name: 'Music', depth: 0, songs: 7, expanded: false },
    ])
  })

  it('lists an expanded folder’s subfolders, then its songs, one level deeper', () => {
    const { segments, count, missing } = layout('Music', root, listings, new Set(['', 'Jazz']))
    expect(segments.map((s) => (s.kind === 'folder' ? `${s.depth}:${s.path}` : `${s.depth}:${s.folder}×${s.count}`))).toEqual([
      '0:',
      '1:Jazz',
      '2:Jazz/Live',
      '2:Jazz×2',
      '1:Rock',
      '1:×2',
    ])
    expect(count).toBe(1 + 1 + 1 + 2 + 1 + 2)
    expect(missing).toEqual([])
  })

  it('names expanded folders whose listing is still to load, and remembers ones out of view', () => {
    const { segments, missing } = layout('Music', root, listings, new Set(['', 'Rock', 'Jazz/Live']))
    expect(missing).toEqual(['Rock'])
    // Jazz is collapsed, so Jazz/Live (expanded) isn't shown.
    expect(segments.some((s) => s.kind === 'folder' && s.path === 'Jazz/Live')).toBe(false)
  })
})

describe('segmentAt', () => {
  it('finds the segment holding a row', () => {
    const { segments } = layout('Music', root, listings, new Set(['', 'Jazz']))
    expect(segmentAt(segments, 0)).toMatchObject({ kind: 'folder', path: '' })
    expect(segmentAt(segments, 3)).toMatchObject({ kind: 'files', folder: 'Jazz', start: 3 })
    expect(segmentAt(segments, 4)).toMatchObject({ kind: 'files', folder: 'Jazz', start: 3 })
    expect(segmentAt(segments, 5)).toMatchObject({ kind: 'folder', path: 'Rock' })
    expect(segmentAt(segments, 7)).toMatchObject({ kind: 'files', folder: '' })
  })
})

describe('ancestors', () => {
  it('runs from the root folder down to the folder', () => {
    expect(ancestors('')).toEqual([''])
    expect(ancestors('House/2024')).toEqual(['', 'House', 'House/2024'])
  })
})

describe('subfolder', () => {
  it('joins with a slash, except at the root folder', () => {
    expect(subfolder('', 'Jazz')).toBe('Jazz')
    expect(subfolder('Jazz', 'Live')).toBe('Jazz/Live')
  })
})

describe('parentFolder', () => {
  it('drops the file name', () => {
    expect(parentFolder('Alpha/x/z.mp3')).toBe('Alpha/x')
    expect(parentFolder('a.flac')).toBe('')
  })
})
