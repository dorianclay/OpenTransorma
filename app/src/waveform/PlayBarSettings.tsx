// Settings → Appearance → Play bar (docs/spec/waveform.md, "The user's choices"): the
// waveform's switch and, while it is on, how it looks. Kept on this device (device.json).
import { DEFAULT_LOOK } from './api'
import type { Look } from './api'
import { changeWaveform, useWaveformSettings } from './store'
import './waveform.css'

const CHOICES: { [K in keyof Look]: { name: string; options: [Look[K], string][] } } = {
  colours: {
    name: 'Colours',
    options: [
      ['warm', 'Warm blend'],
      ['dj', 'DJ blend'],
      ['layers', 'Three layers'],
      ['accent', 'One colour'],
    ],
  },
  shape: {
    name: 'Shape',
    options: [
      ['bars', 'Bars'],
      ['filled', 'Filled'],
    ],
  },
  sides: {
    name: 'Sides',
    options: [
      ['one', 'One-sided'],
      ['mirrored', 'Mirrored'],
    ],
  },
  height: {
    name: 'Height',
    options: [
      ['short', 'Short'],
      ['medium', 'Medium'],
      ['tall', 'Tall'],
    ],
  },
}

const KEYS = Object.keys(CHOICES) as (keyof Look)[]

export function PlayBarSettingsPanel() {
  const { settings, error } = useWaveformSettings()
  return (
    <div role="group" aria-labelledby="play-bar-heading">
      <h3 id="play-bar-heading" className="settings-subheading">
        Play bar
      </h3>
      {settings && (
        <label className="settings-switch">
          <input
            type="checkbox"
            role="switch"
            checked={settings.on}
            onChange={(e) => changeWaveform({ on: e.target.checked })}
          />
          Show the song's waveform
        </label>
      )}
      <p className="muted small settings-note">Takes the plain seek bar's place while a song plays.</p>
      {settings?.on && (
        <>
          {KEYS.map((key) => (
            <div key={key} role="radiogroup" aria-label={CHOICES[key].name} className="play-bar-choice">
              <span className="muted">{CHOICES[key].name}</span>
              {CHOICES[key].options.map(([value, label]) => (
                <label key={value} className="settings-choice">
                  <input
                    type="radio"
                    name={`play-bar-${key}`}
                    value={value}
                    checked={settings[key] === value}
                    onChange={() => changeWaveform({ [key]: value })}
                  />
                  {label}
                </label>
              ))}
            </div>
          ))}
          <button
            type="button"
            className="button play-bar-reset"
            disabled={KEYS.every((key) => settings[key] === DEFAULT_LOOK[key])}
            onClick={() => changeWaveform(DEFAULT_LOOK)}
          >
            Reset to defaults
          </button>
        </>
      )}
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
    </div>
  )
}
