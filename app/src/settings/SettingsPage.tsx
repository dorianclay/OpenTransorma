// Settings: this device's settings, section by section: Appearance, online lookup,
// Last.fm, then Diagnostics (the log file).
import { LastfmSettingsSection } from '../lastfm/LastfmSettings'
import { LookupSettingsSection } from '../lookup/LookupSettings'
import { useScrollRestore } from '../scroll'
import { AppearanceSection } from './AppearanceSettings'
import { DiagnosticsSection } from './DiagnosticsSettings'
import './settings.css'

export function SettingsPage() {
  useScrollRestore('page', true)
  return (
    <section className="page-body settings">
      <h1 className="page-title">Settings</h1>
      <AppearanceSection />
      <LookupSettingsSection />
      <LastfmSettingsSection />
      <DiagnosticsSection />
    </section>
  )
}
