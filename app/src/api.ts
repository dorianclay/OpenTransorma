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
  positionMs: number
  durationMs: number | null
  /** 0 to 1, linear. */
  volume: number
  /** The chosen output device's id; null follows the system default. */
  outputDevice: string | null
}

export type OutputDevice = {
  id: string
  name: string
  isDefault: boolean
}

/** Emitted as the `player-event` Tauri event. */
export type PlayerEvent =
  | { type: 'started'; path: string }
  | { type: 'ended'; path: string }
  | { type: 'advanced'; from: string; path: string }
  | { type: 'failed'; path: string; message: string }
  | { type: 'outputChanged'; device: OutputDevice }
  | { type: 'outputLost'; message: string }
  /** The chosen device couldn't be opened (or didn't open in time); playback carries on where it was. */
  | { type: 'outputFailed'; device: OutputDevice; message: string }

export const coreVersion = () => invoke<string>('core_version')
export const listSongs = (folder: string) => invoke<SongEntry[]>('list_songs', { folder })
export const play = (path: string) => invoke<PlayerStatus>('play', { path })
export const pause = () => invoke<PlayerStatus>('pause')
export const resume = () => invoke<PlayerStatus>('resume')
export const stop = () => invoke<PlayerStatus>('stop')
export const seek = (positionMs: number) => invoke<PlayerStatus>('seek', { positionMs })
export const setVolume = (volume: number) => invoke<PlayerStatus>('set_volume', { volume })
export const outputDevices = () => invoke<OutputDevice[]>('output_devices')
export const setOutputDevice = (id: string | null) =>
  invoke<PlayerStatus>('set_output_device', { id })
export const playerStatus = () => invoke<PlayerStatus>('player_status')
