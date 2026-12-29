// PROTOTYPE (#180): a theme switch for trying it out. Not part of the design.
import { THEME_CHOICES, THEME_LABEL, setThemeChoice, useThemeChoice } from '../../theme'

export function Switcher() {
  const theme = useThemeChoice()
  return (
    <aside className="proto proto-bar" aria-label="Prototype controls">
      Prototype theme
      {THEME_CHOICES.map((t) => (
        <button key={t} type="button" aria-pressed={t === theme} onClick={() => setThemeChoice(t)}>{THEME_LABEL[t]}</button>
      ))}
    </aside>
  )
}
