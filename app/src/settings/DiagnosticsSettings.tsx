// Settings' "Diagnostics" section (#168): where the log file is, and **Show log file**,
// which reveals it in Finder, Explorer or the file manager. The commands are in
// app/src-tauri/src/diagnostics.rs.
import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'

const logFolder = () => invoke<string>('log_folder')
const revealLogFolder = () => invoke<null>('reveal_log_folder')

export function DiagnosticsSection() {
  const [folder, setFolder] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let gone = false
    logFolder().then(
      (f) => {
        if (!gone) setFolder(f)
      },
      (e) => {
        if (!gone) setError(String(e))
      },
    )
    return () => {
      gone = true
    }
  }, [])

  const show = () =>
    revealLogFolder().then(
      () => setError(null),
      (e) => setError(String(e)),
    )

  return (
    <section className="settings-section" aria-labelledby="diagnostics-heading">
      <h2 id="diagnostics-heading" className="settings-heading">
        Diagnostics
      </h2>
      <h3 className="settings-subheading">Log file</h3>
      <p className="muted small settings-note">
        The app keeps a log of what it did and what went wrong. If you report a problem, attach the log file. It holds
        no music files and no list of your library.
      </p>
      <div className="settings-row">
        <code className="settings-path" aria-label="Log folder">
          {folder ?? ''}
        </code>
        <button type="button" className="button" disabled={!folder} onClick={() => void show()}>
          Show log file
        </button>
      </div>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
    </section>
  )
}
