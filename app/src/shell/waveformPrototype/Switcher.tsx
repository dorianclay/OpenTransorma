// PROTOTYPE (#180): the floating bar that switches variants and looks. Not part of the design.
import { useEffect, useState } from 'react'
import { setThemeChoice, useThemeChoice } from '../../theme'
import { NAMES, VARIANTS, resetLook, setLook, setVariant, useProto } from './store'
import type { Look } from './store'

const CHOICES: [keyof Look, string, [string, string][]][] = [
  ['colours', 'Colours', [['warm', 'Warm blend'], ['dj', 'DJ blend'], ['bands', 'Three layers'], ['accent', 'One colour']]],
  ['shape', 'Shape', [['bars', 'Bars'], ['filled', 'Filled']]],
  ['sides', 'Sides', [['mirrored', 'Mirrored'], ['one', 'One-sided']]],
  ['played', 'Played', [['fade', 'Rest faded'], ['dim', 'Played dimmed'], ['grey', 'Rest grey']]],
]

function Row({ name, options, value, pick }: { name: string; options: [string, string][]; value: string; pick: (v: string) => void }) {
  return (
    <div className="proto-row">
      <span>{name}</span>
      {options.map(([v, label]) => (
        <button key={v} type="button" aria-pressed={v === value} onClick={() => pick(v)}>{label}</button>
      ))}
    </div>
  )
}

export function Switcher() {
  const { variant, look, changed } = useProto()
  const theme = useThemeChoice()
  const [open, setOpen] = useState(true)
  const go = (by: number) => setVariant(VARIANTS[(VARIANTS.indexOf(variant) + by + VARIANTS.length) % VARIANTS.length])
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // The waveform and the other sliders have arrow keys of their own.
      if ((e.target as Element).closest?.('input, textarea, [role=slider], [contenteditable]')) return
      if (e.key === 'ArrowLeft') go(-1)
      if (e.key === 'ArrowRight') go(1)
    }
    addEventListener('keydown', onKey)
    return () => removeEventListener('keydown', onKey)
  })
  return (
    <aside className="proto" aria-label="Prototype controls">
      {open && (
        <div className="proto-panel">
          {variant !== 'off' && CHOICES.map(([key, name, options]) => (
            <Row key={key} name={name} options={options} value={String(look[key])} pick={(v) => setLook(key, v)} />
          ))}
          {variant !== 'off' && (
            <label className="proto-row">
              <span>Height</span>
              <input type="range" min={20} max={72} value={look.height} onChange={(e) => setLook('height', Number(e.target.value))} />
              {look.height} px
            </label>
          )}
          <Row name="Theme" options={[['system', 'System'], ['light', 'Light'], ['dark', 'Dark']]} value={theme} pick={(v) => setThemeChoice(v as typeof theme)} />
        </div>
      )}
      <div className="proto-bar">
        <button type="button" aria-label="Previous option" onClick={() => go(-1)}>←</button>
        <strong>{variant === 'off' ? 'Off' : variant}: {NAMES[variant]}</strong>
        <button type="button" aria-label="Next option" onClick={() => go(1)}>→</button>
        {changed && variant !== 'off' && <button type="button" onClick={resetLook}>Reset look</button>}
        <button type="button" onClick={() => setOpen(!open)}>{open ? 'Hide choices' : 'Show choices'}</button>
      </div>
    </aside>
  )
}
