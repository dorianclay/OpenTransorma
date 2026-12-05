// Settings: this device's settings, section by section. Only online lookup lives here
// so far.
import { LookupSettingsSection } from '../lookup/LookupSettings'
import './settings.css'

export function SettingsPage() {
  return (
    <section className="page-body settings">
      <h1 className="page-title">Settings</h1>
      <LookupSettingsSection />
    </section>
  )
}
