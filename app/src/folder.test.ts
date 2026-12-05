import { describe, expect, it } from 'vitest'
import { breadcrumbs, parentFolder, subfolder } from './folder'

describe('breadcrumbs', () => {
  it('starts at the Root Folder', () => {
    expect(breadcrumbs('Music', '')).toEqual([{ name: 'Music', folder: '' }])
  })

  it('walks down to a folder inside it', () => {
    expect(breadcrumbs('Music', 'House/2024')).toEqual([
      { name: 'Music', folder: '' },
      { name: 'House', folder: 'House' },
      { name: '2024', folder: 'House/2024' },
    ])
  })
})

describe('subfolder', () => {
  it('joins with a slash, except at the Root Folder', () => {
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
