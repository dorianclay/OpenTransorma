// Settings: this device's settings, section by section: Appearance, then online lookup.
import { LookupSettingsSection } from '../lookup/LookupSettings'
import { AppearanceSection } from './AppearanceSettings'
import './settings.css'

export function SettingsPage() {
  return (
    <section className="page-body settings">
      <h1 className="page-title">Settings</h1>
      <AppearanceSection />
      <LookupSettingsSection />
    </section>
  )
}
