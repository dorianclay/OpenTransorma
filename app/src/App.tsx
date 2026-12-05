import { useEffect, useState } from 'react'
import { open } from '@tauri-apps/plugin-dialog'
import * as api from './api'
import type { PlayerStatus, SongEntry } from './api'

const STOPPED: PlayerStatus = {
  state: 'stopped',
  path: null,
  positionMs: 0,
  durationMs: null,
  volume: 1,
  outputDevice: null,
}

export default function App() {
  const [coreVersion, setCoreVersion] = useState<string | null>(null)
  const [folder, setFolder] = useState<string | null>(null)
  const [songs, setSongs] = useState<SongEntry[]>([])
  const [scanning, setScanning] = useState(false)
  const [status, setStatus] = useState<PlayerStatus>(STOPPED)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    api.coreVersion().then(setCoreVersion, () => setCoreVersion(null))
  }, [])

  // Notice when a song finishes on its own.
  useEffect(() => {
    if (status.state !== 'playing') return
    const timer = setInterval(() => {
      api.playerStatus().then(setStatus, () => {})
    }, 1000)
    return () => clearInterval(timer)
  }, [status.state])

  async function chooseFolder() {
    const picked = await open({ directory: true, multiple: false })
    if (typeof picked !== 'string') return
    setFolder(picked)
    setError(null)
    setScanning(true)
    try {
      setSongs(await api.listSongs(picked))
    } catch (e) {
      setSongs([])
      setError(String(e))
    } finally {
      setScanning(false)
    }
  }

  async function playSong(song: SongEntry) {
    setError(null)
    try {
      setStatus(await api.play(song.path))
    } catch (e) {
      setError(`Couldn't play ${song.title}: ${e}`)
    }
  }

  async function togglePause() {
    setStatus(await (status.state === 'paused' ? api.resume() : api.pause()))
  }

  const nowPlaying = songs.find((s) => s.path === status.path)

  return (
    <main className="app">
      <header className="toolbar">
        <h1>OpenTransorma</h1>
        <button type="button" onClick={chooseFolder}>
          Choose folder…
        </button>
        <span className="muted folder">{folder ?? 'No folder chosen'}</span>
      </header>

      <section className="transport" aria-label="Now playing">
        <span className="now-playing">
          {nowPlaying
            ? `${nowPlaying.title}${nowPlaying.artist ? ` · ${nowPlaying.artist}` : ''}`
            : 'Nothing playing'}
        </span>
        <button type="button" onClick={togglePause} disabled={status.state === 'stopped'}>
          {status.state === 'paused' ? 'Resume' : 'Pause'}
        </button>
      </section>

      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}

      <section className="songs">
        {scanning ? (
          <p className="muted">Scanning…</p>
        ) : songs.length > 0 ? (
          <table>
            <thead>
              <tr>
                <th>Title</th>
                <th>Artist</th>
              </tr>
            </thead>
            <tbody>
              {songs.map((song) => (
                <tr
                  key={song.path}
                  className={song.path === status.path ? 'current' : undefined}
                  onClick={() => playSong(song)}
                  title={song.path}
                >
                  <td>
                    {song.title}
                    {song.cloudOnly && <span className="muted"> (cloud-only)</span>}
                  </td>
                  <td>{song.artist ?? ''}</td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : folder ? (
          <p className="muted">No audio files in this folder.</p>
        ) : (
          <p className="muted">Choose a folder to list its songs.</p>
        )}
      </section>

      <footer className="muted">
        {coreVersion ? `core ${coreVersion}` : 'core not connected'}
      </footer>
    </main>
  )
}
