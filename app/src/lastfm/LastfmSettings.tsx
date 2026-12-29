// Settings' "Last.fm" section: the user's own API key, connecting an account in the
// browser, and once connected a short status, the switches, and ways out.
import { useEffect, useState } from 'react'
import type { FormEvent } from 'react'
import { ask } from '../crate/ask'
import * as api from './api'
import type { Connecting, LastfmView } from './api'
import { refreshLastfm, useLastfm } from './store'
import { PROBLEMS, WHAT_IS_SENT, plays, statusText } from './text'

/** How often "5 minutes ago" is worked out again. */
const TICK_MS = 30_000

export function LastfmSettingsSection() {
  const view = useLastfm()
  const [key, setKey] = useState('')
  const [secret, setSecret] = useState('')
  const [otherKey, setOtherKey] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const act = async (action: () => Promise<void>) => {
    setError(null)
    try {
      await action()
    } catch (e) {
      setError(String(e))
    }
    return refreshLastfm()
  }

  async function connect(typed: { key: string; secret: string } | null) {
    const now = await act(() => api.connectLastfm(typed))
    // Kept while they were refused, so only the wrong one has to be pasted again.
    if (!now || now.connectError) return
    setKey('')
    setSecret('')
    setOtherKey(false)
  }

  async function disconnect() {
    // Read again: one may have been added since.
    const waiting = (await refreshLastfm())?.waiting ?? 0
    const sure =
      waiting === 0 ||
      (await ask(
        'Disconnect Last.fm?',
        `${plays(waiting)} still waiting to be sent will be dropped. They stay in your listening history. Your API key and secret are kept.`,
        'Disconnect',
      ))
    if (sure) await act(api.disconnectLastfm)
  }

  async function removeKey() {
    const now = await refreshLastfm()
    const dropped = now?.waiting ? ` ${plays(now.waiting)} still waiting to be sent will be dropped.` : ''
    const sure = await ask(
      'Remove the API key?',
      `Last.fm won't show the secret again. Unless you saved it, you will need a new key, and creating one needs Last.fm Pro.${
        now?.account ? ' This also disconnects Last.fm.' : ''
      }${dropped}`,
      'Remove key',
    )
    if (sure) await act(api.removeKey)
  }

  const problem = view?.problem ?? null
  const connected = view?.account != null && !problem
  // A refused sign-in only needs connecting again; anything else is about the key.
  const typing = view !== null && (!view.hasKey || otherKey || (problem !== null && problem !== 'signIn'))

  return (
    <section className="settings-section" aria-labelledby="lastfm-heading">
      <h2 id="lastfm-heading" className="settings-heading">
        Last.fm
      </h2>
      {view?.account != null && <Status view={view} />}
      {problem && (
        <p className="settings-problem">
          <strong>{PROBLEMS[problem].wrong}</strong> {PROBLEMS[problem].fix} Until then, plays wait, for up to 14 days.
        </p>
      )}
      {view?.connecting ? (
        <ConnectingSteps connecting={view.connecting} view={view} act={act} />
      ) : (
        view &&
        !connected && (
          <>
            {typing ? (
              <KeyForm
                {...{ keyText: key, setKey, secret, setSecret }}
                onConnect={() => void connect({ key, secret })}
                onOpenPage={() => void act(api.openKeyPage)}
                onKeepSaved={view.hasKey && otherKey ? () => setOtherKey(false) : undefined}
              />
            ) : (
              <p className="settings-row">
                {!problem && <span>Your API key and secret are saved.</span>}
                <button type="button" className="button" onClick={() => void connect(null)}>
                  {problem ? 'Connect again' : 'Connect'}
                </button>
                <button type="button" className="button" onClick={() => setOtherKey(true)}>
                  Use a different key
                </button>
              </p>
            )}
            {/* Once written to, Last.fm may lift a suspension: the saved key can be tried again. */}
            {problem === 'suspended' && (
              <p className="settings-row">
                <button type="button" className="button" onClick={() => void connect(null)}>
                  Connect again with the saved key
                </button>
              </p>
            )}
          </>
        )
      )}
      {(error ?? view?.connectError) && (
        <p role="alert" className="error">
          {error ?? view?.connectError}
        </p>
      )}
      {view?.account != null && (
        <>
          <label className="settings-switch">
            <input
              type="checkbox"
              role="switch"
              checked={view.sendPlays}
              onChange={(e) => {
                const on = e.target.checked
                void act(() => api.setSendPlays(on))
              }}
            />
            Send plays
          </label>
          <p className="muted small settings-note">
            Songs you play while this is off are never sent, even if you turn it on later. They still count in your
            listening history.
          </p>
          <label className="settings-switch">
            <input
              type="checkbox"
              role="switch"
              checked={view.showNowPlaying}
              onChange={(e) => {
                const on = e.target.checked
                void act(() => api.setShowNowPlaying(on))
              }}
            />
            Show what's playing now
          </label>
          <p className="muted small settings-note">
            Your Last.fm profile shows each song while you play it. Nothing is shown while Send plays is off.
          </p>
        </>
      )}
      <p className="muted small settings-note">{WHAT_IS_SENT}</p>
      {view?.hasKey && (
        <p className="settings-row">
          {view.account != null && (
            <button type="button" className="button" onClick={() => void disconnect()}>
              Disconnect
            </button>
          )}
          <button type="button" className="button" onClick={() => void removeKey()}>
            Remove key
          </button>
        </p>
      )}
    </section>
  )
}

function Status({ view }: { view: LastfmView }) {
  const [now, setNow] = useState(Date.now)
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), TICK_MS)
    return () => clearInterval(timer)
  }, [])
  // A Play sent since the last tick was sent just now.
  return (
    <p className="small" role="status">
      {statusText(view, now)}
    </p>
  )
}

function ConnectingSteps({
  connecting,
  view,
  act,
}: {
  connecting: Connecting
  view: LastfmView
  act: (action: () => Promise<void>) => Promise<unknown>
}) {
  return (
    <>
      <p role="status">
        {connecting.stage === 'checking' && 'Checking the key with Last.fm…'}
        {connecting.stage === 'allowing' &&
          'Allow access on the Last.fm page that opened in your browser. Waiting for you to do that…'}
        {connecting.stage === 'otherAccount' &&
          `You allowed access for ${connecting.account}, but ${plays(connecting.waiting)} still ` +
            `${connecting.waiting === 1 ? 'waits' : 'wait'} to be sent to ${view.account}. ` +
            `Connecting ${connecting.account} drops ${connecting.waiting === 1 ? 'it' : 'them'}.`}
      </p>
      <p className="settings-row">
        {connecting.stage === 'otherAccount' && (
          <button type="button" className="button" onClick={() => void act(api.confirmAccount)}>
            Connect {connecting.account}
          </button>
        )}
        <button type="button" className="button" onClick={() => void act(api.cancelConnecting)}>
          Cancel
        </button>
      </p>
    </>
  )
}

function KeyForm({
  keyText,
  setKey,
  secret,
  setSecret,
  onConnect,
  onOpenPage,
  onKeepSaved,
}: {
  keyText: string
  setKey: (text: string) => void
  secret: string
  setSecret: (text: string) => void
  onConnect: () => void
  onOpenPage: () => void
  onKeepSaved?: () => void
}) {
  const field = (label: string, value: string, set: (text: string) => void) => (
    <p className="settings-row">
      <input
        type="password"
        className="settings-input"
        aria-label={label}
        placeholder={label}
        autoComplete="off"
        spellCheck={false}
        value={value}
        onChange={(e) => set(e.target.value)}
      />
    </p>
  )
  return (
    <form
      onSubmit={(e: FormEvent) => {
        e.preventDefault()
        if (keyText.trim() && secret.trim()) onConnect()
      }}
    >
      <p className="muted small settings-note">
        OpenTransorma connects with your own Last.fm API key. Creating a new one needs a paid Last.fm Pro account; using
        one you already have doesn't. Last.fm shows the shared secret only once, so save it somewhere safe.
      </p>
      <p className="settings-row">
        <button type="button" className="button" onClick={onOpenPage}>
          Create an API key on Last.fm
        </button>
      </p>
      {field('Last.fm API key', keyText, setKey)}
      {field('Last.fm shared secret', secret, setSecret)}
      <p className="settings-row">
        <button type="submit" className="button" disabled={!keyText.trim() || !secret.trim()}>
          Connect
        </button>
        {onKeepSaved && (
          <button type="button" className="button" onClick={onKeepSaved}>
            Keep the saved key
          </button>
        )}
      </p>
    </form>
  )
}
