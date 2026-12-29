// PROTOTYPE (#180): Settings, Appearance, Play bar.
import { CHOICES, resetLook, setLook, setOn, useProto } from './store'
import type { Look } from './store'

export function PlayBarSettings() {
  const { on, look, isDefault } = useProto()
  return (
    <>
      <h3 className="settings-subheading">Play bar</h3>
      <label className="settings-switch">
        <input type="checkbox" role="switch" checked={on} onChange={(e) => setOn(e.target.checked)} />
        Show the song’s waveform
      </label>
      <p className="muted small settings-note">Takes the plain seek bar’s place.</p>
      {on && (
        <>
          {(Object.keys(CHOICES) as (keyof Look)[]).map((key) => (
            <div key={key} role="radiogroup" aria-label={CHOICES[key].name} className="wf-choice">
              <span className="muted">{CHOICES[key].name}</span>
              {CHOICES[key].options.map(([value, label]) => (
                <label key={value} className="settings-choice">
                  <input type="radio" name={`wf-${key}`} checked={look[key] === value} onChange={() => setLook(key, value)} />
                  {label}
                </label>
              ))}
            </div>
          ))}
          <button type="button" className="button" disabled={isDefault} onClick={resetLook}>
            Reset to defaults
          </button>
        </>
      )}
    </>
  )
}
