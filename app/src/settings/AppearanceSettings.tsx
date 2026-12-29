// Settings' "Appearance" section: System (the default; follows the OS, and changes
// when it does), Light or Dark. Kept on this device (theme.ts). Then the app icon
// (AppIconSettings.tsx).
import { AppIconSettingsPanel } from './AppIconSettings'
import { setOn, useProto } from '../shell/waveformPrototype/store'
import { THEME_CHOICES, THEME_LABEL, setThemeChoice, useThemeChoice } from '../theme'

export function AppearanceSection() {
  const theme = useThemeChoice()
  const waveform = useProto().variant !== 'off'
  return (
    <section className="settings-section" aria-labelledby="appearance-heading">
      <h2 id="appearance-heading" className="settings-heading">
        Appearance
      </h2>
      <div role="radiogroup" aria-labelledby="appearance-heading" className="settings-choices">
        {THEME_CHOICES.map((choice) => (
          <label key={choice} className="settings-choice">
            <input
              type="radio"
              name="appearance"
              value={choice}
              checked={theme === choice}
              onChange={() => setThemeChoice(choice)}
            />
            {THEME_LABEL[choice]}
          </label>
        ))}
      </div>
      <p className="muted small settings-note">System follows this computer's light or dark setting as it changes.</p>
      {/* PROTOTYPE (#180) */}
      <h3 className="settings-subheading">Play bar</h3>
      <label className="settings-switch">
        <input type="checkbox" role="switch" checked={waveform} onChange={(e) => setOn(e.target.checked)} />
        Show the song’s waveform
      </label>
      <p className="muted small settings-note">Takes the plain seek bar’s place. Colours show bass, middle and treble.</p>
      <AppIconSettingsPanel />
    </section>
  )
}
