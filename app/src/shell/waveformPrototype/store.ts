// PROTOTYPE (#180): which variant and looks are shown, kept in the URL.
import { useSyncExternalStore } from 'react'

export type Variant = 'A' | 'B' | 'C' | 'off'
export type Look = {
  colours: 'warm' | 'dj' | 'bands' | 'accent'
  shape: 'bars' | 'filled'
  sides: 'mirrored' | 'one'
  played: 'fade' | 'dim' | 'grey'
  height: number
}
export const VARIANTS: Variant[] = ['A', 'B', 'C', 'off']
export const NAMES: Record<Variant, string> = {
  A: 'In the seek bar’s place',
  B: 'Strip across the window',
  C: 'One line, beside the buttons',
  off: 'Today’s plain seek bar',
}
const OWN: Record<Variant, Look> = {
  A: { colours: 'warm', shape: 'bars', sides: 'mirrored', played: 'fade', height: 34 },
  B: { colours: 'bands', shape: 'filled', sides: 'one', played: 'dim', height: 48 },
  C: { colours: 'dj', shape: 'filled', sides: 'mirrored', played: 'grey', height: 46 },
  off: { colours: 'warm', shape: 'bars', sides: 'mirrored', played: 'fade', height: 34 },
}

type State = { variant: Variant; look: Look; changed: boolean }
const subscribers = new Set<() => void>()
let state = read()

function read(): State {
  const q = new URLSearchParams(location.search)
  const variant = VARIANTS.find((v) => v === q.get('variant')) ?? 'A'
  const mine: Record<string, unknown> = {}
  for (const key of Object.keys(OWN.A)) {
    const value = q.get(key)
    if (value !== null) mine[key] = key === 'height' ? Number(value) : value
  }
  return { variant, look: { ...OWN[variant], ...mine }, changed: Object.keys(mine).length > 0 }
}
function write(change: (q: URLSearchParams) => void) {
  const q = new URLSearchParams(location.search)
  change(q)
  history.replaceState(null, '', `?${q}`)
  state = read()
  subscribers.forEach((f) => f())
}
let last: Variant = state.variant === 'off' ? 'A' : state.variant
export const setVariant = (v: Variant) => {
  if (v !== 'off') last = v
  write((q) => q.set('variant', v))
}
export const setOn = (on: boolean) => setVariant(on ? last : 'off')
export const setLook = (key: keyof Look, value: string | number) => write((q) => q.set(key, String(value)))
export const resetLook = () => write((q) => Object.keys(OWN.A).forEach((k) => q.delete(k)))
export const useProto = () =>
  useSyncExternalStore((f) => (subscribers.add(f), () => void subscribers.delete(f)), () => state)
