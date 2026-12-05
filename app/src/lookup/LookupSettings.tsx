// Settings' "Online lookup" section: the switch (off by default), what is sent and to
// whom, the Discogs token, and what the lookup is doing.
import { useCallback, useEffect, useState } from 'react'
import type { FormEvent } from 'react'
import { listen } from '@tauri-apps/api/event'
import type { LookupSettings as Settings, LookupStatus } from './api'
import { lookupSettings, lookupStatus, setDiscogsToken, setLookupEnabled } from './api'
import { WHAT_IS_SENT } from './lookUp'

function activityText(status: LookupStatus): string {
  const progress = status.progress
  const due = progress && progress.due > 0 ? ` ${progress.due} Songs still to check.` : ''
  switch (status.activity) {
    case 'off':
      return 'Off.'
    case 'idle':
      return progress ? `Up to date: ${progress.checked} Songs checked.${due}` : 'Waiting for a Library.'
    case 'working':
      return `Looking up…${due}`
    case 'waiting':
      return `Offline or a service is busy: trying again later.${due}`
  }
}

export function LookupSettingsSection() {
  const [settings, setSettings] = useState<Settings | null>(null)
  const [status, setStatus] = useState<LookupStatus | null>(null)
  const [token, setToken] = useState('')
  const [error, setError] = useState<string | null>(null)

  const refresh = useCallback(() => {
    lookupStatus().then(setStatus, () => setStatus(null))
  }, [])

  useEffect(() => {
    lookupSettings().then(setSettings, (e) => setError(String(e)))
    refresh()
    let stop: (() => void) | undefined
    let gone = false
    void listen('lookup-status', refresh).then((unlisten) => {
      if (gone) unlisten()
      else stop = unlisten
    })
    return () => {
      gone = true
      stop?.()
    }
  }, [refresh])

  const act = (p: Promise<Settings>) =>
    p.then(
      (s) => {
        setSettings(s)
        setError(null)
        refresh()
      },
      (e) => setError(String(e)),
    )

  function saveToken(e: FormEvent) {
    e.preventDefault()
    if (!token.trim()) return
    void act(setDiscogsToken(token.trim()))
    setToken('')
  }

  return (
    <section className="settings-section" aria-labelledby="lookup-heading">
      <h2 id="lookup-heading" className="settings-heading">
        Online lookup
      </h2>
      <label className="settings-switch">
        <input
          type="checkbox"
          role="switch"
          checked={settings?.enabled ?? false}
          disabled={!settings}
          onChange={(e) => void act(setLookupEnabled(e.target.checked))}
        />
        Look up missing Tags and covers online
      </label>
      <p className="muted small settings-note">{WHAT_IS_SENT}</p>
      {settings?.enabled && status && (
        <p className="small" role="status">
          {activityText(status)}
          {status.discogsRefused && ' Discogs refused the token: check it.'}
        </p>
      )}
      <h3 className="settings-subheading">Discogs</h3>
      <p className="muted small settings-note">
        Discogs gives Genres and Styles, and covers MusicBrainz lacks. It is used only with your personal access token
        (Discogs → Settings → Developers). The token stays on this computer, in its own settings, and is never saved in
        the Library.
      </p>
      {settings?.hasDiscogsToken ? (
        <p className="settings-row">
          <span>A token is saved.</span>
          <button type="button" className="button" onClick={() => void act(setDiscogsToken(null))}>
            Remove token
          </button>
        </p>
      ) : (
        <form className="settings-row" onSubmit={saveToken}>
          <input
            type="password"
            className="settings-input"
            aria-label="Discogs personal access token"
            placeholder="Discogs personal access token"
            autoComplete="off"
            spellCheck={false}
            value={token}
            disabled={!settings}
            onChange={(e) => setToken(e.target.value)}
          />
          <button type="submit" className="button" disabled={!settings || !token.trim()}>
            Save token
          </button>
        </form>
      )}
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
    </section>
  )
}
