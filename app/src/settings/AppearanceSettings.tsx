// Settings' "Appearance" section: System (the default; follows the OS, and changes
// when it does), Light or Dark. Kept on this device (theme.ts). Then the play bar
// (waveform/PlayBarSettings.tsx) and the app icon (AppIconSettings.tsx).
import { AppIconSettingsPanel } from './AppIconSettings'
import { THEME_CHOICES, THEME_LABEL, setThemeChoice, useThemeChoice } from '../theme'
import { PlayBarSettingsPanel } from '../waveform/PlayBarSettings'

export function AppearanceSection() {
  const theme = useThemeChoice()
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
      <PlayBarSettingsPanel />
      <AppIconSettingsPanel />
    </section>
  )
}
