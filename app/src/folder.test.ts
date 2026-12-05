import { describe, expect, it } from 'vitest'
import { breadcrumbs, parentFolder, subfolders } from './folder'

const song = (path: string) => ({ path, title: '', artist: null, cloudOnly: false })

describe('breadcrumbs', () => {
  it('starts at the chosen folder', () => {
    expect(breadcrumbs('/m/Music', '/m/Music')).toEqual([{ name: 'Music', path: '/m/Music' }])
  })

  it('walks down to a folder inside it', () => {
    expect(breadcrumbs('/m/Music', '/m/Music/House/2024')).toEqual([
      { name: 'Music', path: '/m/Music' },
      { name: 'House', path: '/m/Music/House' },
      { name: '2024', path: '/m/Music/House/2024' },
    ])
  })

  it('does not mistake a sibling with the same prefix for a folder inside', () => {
    expect(breadcrumbs('/m/Music', '/m/Musicals')).toHaveLength(1)
  })

  it('handles Windows paths', () => {
    expect(breadcrumbs('C:\\Users\\x\\Music', 'C:\\Users\\x\\Music\\Jazz')).toEqual([
      { name: 'Music', path: 'C:\\Users\\x\\Music' },
      { name: 'Jazz', path: 'C:\\Users\\x\\Music\\Jazz' },
    ])
  })
})

describe('subfolders', () => {
  it('lists the folders directly inside, by name, once each', () => {
    const songs = [song('/m/b.mp3'), song('/m/Zed/a.mp3'), song('/m/Alpha/x/y.mp3'), song('/m/Alpha/z.mp3')]
    expect(subfolders('/m', songs)).toEqual([
      { name: 'Alpha', path: '/m/Alpha' },
      { name: 'Zed', path: '/m/Zed' },
    ])
  })

  it('handles Windows paths', () => {
    expect(subfolders('C:\\M', [song('C:\\M\\Jazz\\a.flac')])).toEqual([{ name: 'Jazz', path: 'C:\\M\\Jazz' }])
  })
})

describe('parentFolder', () => {
  it('drops the file name', () => {
    expect(parentFolder('/m/Alpha/z.mp3')).toBe('/m/Alpha')
    expect(parentFolder('C:\\M\\a.flac')).toBe('C:\\M')
  })
})
