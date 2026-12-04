import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'

export default function App() {
  const [coreVersion, setCoreVersion] = useState<string | null>(null)

  useEffect(() => {
    invoke<string>('core_version')
      .then(setCoreVersion)
      .catch(() => setCoreVersion(null))
  }, [])

  return (
    <main className="shell">
      <h1>OpenTransorma</h1>
      <p className="muted">
        {coreVersion ? `core ${coreVersion}` : 'core not connected'}
      </p>
    </main>
  )
}
