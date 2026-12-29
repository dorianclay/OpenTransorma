// PROTOTYPE (#180): a pretend Rust side, enough for the shell, Files and Settings.
import { emit } from '@tauri-apps/api/event'
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks'
import type { PlayerStatus, QueueView, Repeat } from '../../api'
import { SONGS } from './songs'

let index = 0
let playing = true
let base = 62_000
let since = performance.now()
let volume = 0.7
let repeat: Repeat = 'all'
let shuffle = false
const song = () => SONGS[index]
const position = () => Math.min(song().durationMs!, base + (playing ? performance.now() - since : 0))
const at = (ms: number) => { base = ms; since = performance.now() }

const status = (): PlayerStatus => ({
  state: playing ? 'playing' : 'paused', path: `/music/${song().relPath}`, positionMs: Math.round(position()),
  durationMs: song().durationMs, volume, outputDevice: null,
})
const queue = (): QueueView => ({
  entries: SONGS.map((s) => ({ id: `e-${s.id}`, song: s.id, artist: s.artist, origin: { type: 'user' } })),
  currentIndex: index, repeat, shuffle, canUndo: false, status: playing ? 'playing' : 'paused',
  positionMs: Math.round(position()), current: song(),
})
const go = (to: number) => { index = (to + SONGS.length) % SONGS.length; at(0); playing = true; return queue() }
setInterval(() => {
  if (playing && position() >= song().durationMs!) {
    if (repeat === 'one') at(0)
    else go(index + 1)
    void emit('queue-event', { type: 'changed' })
  }
}, 250)

async function cover(id: string): Promise<ArrayBuffer> {
  const canvas = Object.assign(document.createElement('canvas'), { width: 240, height: 240 })
  const c = canvas.getContext('2d')!
  const hue = SONGS.findIndex((s) => s.id === id) * 55 + 15
  const g = c.createLinearGradient(0, 0, 240, 240)
  g.addColorStop(0, `hsl(${hue} 55% 58%)`)
  g.addColorStop(1, `hsl(${hue + 40} 45% 30%)`)
  c.fillStyle = g
  c.fillRect(0, 0, 240, 240)
  const blob = await new Promise<Blob | null>((done) => canvas.toBlob(done))
  return blob!.arrayBuffer()
}

type Args = Record<string, never> & { [key: string]: unknown }
export function install() {
  mockWindows('main')
  mockIPC((cmd, payload) => {
    const a = (payload ?? {}) as Args
    switch (cmd) {
      case 'core_version': return 'prototype'
      case 'library_status':
        return { state: 'open', libraryId: 'prototype', rootFolder: '/music', readOnly: null, divergence: null, activity: { kind: 'idle' } }
      case 'folder_listing': return { rootName: 'Made-up Songs', count: SONGS.length, subfolders: [], files: SONGS.length }
      case 'folder_page': return SONGS.slice(a.offset as number, (a.offset as number) + (a.limit as number))
      case 'queue_state': return queue()
      case 'player_status': return status()
      case 'queue_play_folder': return go(a.index as number)
      case 'queue_jump_to': return go(SONGS.findIndex((s) => `e-${s.id}` === a.entry))
      case 'queue_pause': at(position()); playing = false; return queue()
      case 'queue_resume': since = performance.now(); playing = true; return queue()
      case 'queue_next': return go(index + 1)
      case 'queue_previous': return position() > 3000 ? (at(0), queue()) : go(index - 1)
      case 'queue_set_repeat': repeat = a.repeat as Repeat; return queue()
      case 'queue_set_shuffle': shuffle = a.on as boolean; return queue()
      case 'seek': at(a.positionMs as number); return status()
      case 'set_volume': volume = a.volume as number; return status()
      case 'songs_by_id': return SONGS.filter((s) => (a.ids as string[]).includes(s.id))
      case 'song_artwork': return cover(a.id as string)
      case 'song_details': {
        const s = SONGS.find((s) => s.id === a.id)
        return s ? { song: s, artists: [s.artist], album: null, genres: [], styles: [], tags: [] } : null
      }
      case 'browse_home': return { recentlyAdded: [], recentlyPlayed: [], genres: [] }
      case 'crate_overview': return { badge: 0, dismissed: 0, sections: [], notReadYetBytes: 0 }
      case 'lookup_settings': return { enabled: false, hasDiscogsToken: false }
      case 'lookup_status': return { activity: 'off', queued: 0, discogsRefused: false, progress: null }
      case 'app_icon_settings': return { settings: { crateColour: 'blue', tile: null }, crates: [], tiles: [], platform: 'macos' }
      case 'app_icon_preview': return 'data:image/svg+xml,<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" rx="2" fill="steelblue"/></svg>'
      case 'log_folder': return '/pretend/logs'
      case 'browse_count': case 'import_count': return 0
      case 'playlist_tree': case 'playlist_covers': case 'browse_page': case 'output_devices': case 'queue_undo': return []
      default: return null
    }
  }, { shouldMockEvents: true })
}
