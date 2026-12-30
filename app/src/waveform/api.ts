// Typed wrappers over the waveform's commands in app/src-tauri/src/waveform.rs
// (docs/spec/waveform.md).
import { invoke } from '@tauri-apps/api/core'

export type Look = {
  colours: 'warm' | 'dj' | 'layers' | 'accent'
  shape: 'bars' | 'filled'
  sides: 'one' | 'mirrored'
  height: 'short' | 'medium' | 'tall'
}

export type WaveformSettings = Look & { on: boolean }

/** As in Rust, which decides what a new device starts with. */
export const DEFAULT_LOOK: Look = { colours: 'warm', shape: 'bars', sides: 'one', height: 'medium' }

/** The waveform's height, in CSS px. */
export const HEIGHT_PX: Record<Look['height'], number> = { short: 20, medium: 24, tall: 36 }

/** Levels from 0 to 1 at evenly spaced points over a whole Song. */
export type Wave = Record<'peak' | 'low' | 'mid' | 'high', Float32Array>

/** Four bytes a point (peak, low, mid, high), each the square root of its level. */
export function decodeWave(data: ArrayBuffer): Wave | null {
  const bytes = new Uint8Array(data)
  if (bytes.length === 0 || bytes.length % 4 !== 0) return null
  const levels = (offset: number) =>
    Float32Array.from({ length: bytes.length / 4 }, (_, i) => (bytes[i * 4 + offset] / 255) ** 2)
  return { peak: levels(0), low: levels(1), mid: levels(2), high: levels(3) }
}

export const waveformSettings = () => invoke<WaveformSettings>('waveform_settings')

export const saveWaveformSettings = (settings: WaveformSettings) =>
  invoke<void>('waveform_save_settings', { settings })

/** A Song's waveform, or null while there is none. */
export const waveform = async (song: string): Promise<Wave | null> =>
  decodeWave(await invoke<ArrayBuffer>('waveform', { song }))
