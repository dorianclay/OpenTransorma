// Typed wrappers over the Tauri commands in app/src-tauri/src/lib.rs.
import { invoke } from '@tauri-apps/api/core'

export type SongEntry = {
  path: string
  title: string
  artist: string | null
  cloudOnly: boolean
}

export type PlayState = 'stopped' | 'playing' | 'paused'

export type PlayerStatus = {
  state: PlayState
  path: string | null
}

export const coreVersion = () => invoke<string>('core_version')
export const listSongs = (folder: string) => invoke<SongEntry[]>('list_songs', { folder })
export const play = (path: string) => invoke<PlayerStatus>('play', { path })
export const pause = () => invoke<PlayerStatus>('pause')
export const resume = () => invoke<PlayerStatus>('resume')
export const playerStatus = () => invoke<PlayerStatus>('player_status')
