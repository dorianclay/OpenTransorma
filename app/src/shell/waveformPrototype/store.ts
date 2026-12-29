// PROTOTYPE (#180): the chosen design: layout A, with the user's choices, kept in the URL.
import { useSyncExternalStore } from 'react'

export type Look = {
  colours: 'warm' | 'dj' | 'bands' | 'accent'
  shape: 'bars' | 'filled'
  sides: 'one' | 'mirrored'
  height: 'short' | 'medium' | 'tall'
}
export const HEIGHT: Record<Look['height'], number> = { short: 20, medium: 24, tall: 36 }
export const DEFAULT: Look = { colours: 'warm', shape: 'bars', sides: 'one', height: 'medium' }
export const CHOICES: { [K in keyof Look]: { name: string; options: [Look[K], string][] } } = {
  colours: { name: 'Colours', options: [['warm', 'Warm blend'], ['dj', 'DJ blend'], ['bands', 'Three layers'], ['accent', 'One colour']] },
  shape: { name: 'Shape', options: [['bars', 'Bars'], ['filled', 'Filled']] },
  sides: { name: 'Sides', options: [['one', 'One-sided'], ['mirrored', 'Mirrored']] },
  height: { name: 'Height', options: [['short', 'Short'], ['medium', 'Medium'], ['tall', 'Tall']] },
}
const KEYS = Object.keys(DEFAULT) as (keyof Look)[]

type State = { on: boolean; look: Look; isDefault: boolean }
const subscribers = new Set<() => void>()
let state = read()

function read(): State {
  const q = new URLSearchParams(location.search)
  const look: Record<string, string> = { ...DEFAULT }
  for (const key of KEYS) {
    const value = q.get(key)
    if (CHOICES[key].options.some(([v]) => v === value)) look[key] = value!
  }
  // On here, to be seen at once; the real option is off by default.
  return { on: q.get('waveform') !== 'off', look: look as Look, isDefault: KEYS.every((k) => look[k] === DEFAULT[k]) }
}
function write(change: (q: URLSearchParams) => void) {
  const q = new URLSearchParams(location.search)
  change(q)
  history.replaceState(null, '', `?${q}`)
  state = read()
  subscribers.forEach((f) => f())
}
export const setOn = (on: boolean) => write((q) => q.set('waveform', on ? 'on' : 'off'))
export const setLook = (key: keyof Look, value: string) => write((q) => q.set(key, value))
export const resetLook = () => write((q) => KEYS.forEach((k) => q.delete(k)))
export const useProto = () =>
  useSyncExternalStore((f) => (subscribers.add(f), () => void subscribers.delete(f)), () => state)
