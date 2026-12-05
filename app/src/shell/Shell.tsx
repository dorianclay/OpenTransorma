// The pieces around every view: the top bar (history, search, theme), the
// tabs, the two sidebars that open and close, and the player bar.
import { useEffect, useRef, useState } from 'react'
import type { FormEvent } from 'react'
import { isEditable } from '../keys'
import type { Player } from '../player'
import { songName } from '../player'
import type { Route } from '../routes'
import { Link } from '../router'
import { useRouter } from '../routes'
import { PlaylistsPanel, SaveQueueButton } from '../playlists/Panels'
import type { ThemeChoice } from '../theme'
import { THEME_LABEL } from '../theme'
import { Icon } from './Icon'

export const LEFT_SIDEBAR_ID = 'sidebar-playlists'
export const RIGHT_SIDEBAR_ID = 'sidebar-now-playing'

type Toggle = { open: boolean; toggle: () => void }

export function TopBar({ left, theme }: { left: Toggle; theme: { theme: ThemeChoice; cycle: () => void } }) {
  const { back, forward, canGoBack, canGoForward } = useRouter()
  return (
    <header className="topbar">
      <div className="topbar-start">
        <button
          type="button"
          className="icon-button"
          aria-label="Playlists sidebar"
          aria-expanded={left.open}
          aria-controls={LEFT_SIDEBAR_ID}
          title={left.open ? 'Hide Playlists' : 'Show Playlists'}
          onClick={left.toggle}
        >
          <Icon name="sidebarLeft" />
        </button>
        <button type="button" className="icon-button" aria-label="Back" title="Back" disabled={!canGoBack} onClick={back}>
          <Icon name="back" />
        </button>
        <button
          type="button"
          className="icon-button"
          aria-label="Forward"
          title="Forward"
          disabled={!canGoForward}
          onClick={forward}
        >
          <Icon name="forward" />
        </button>
        <span className="wordmark">OpenTransorma</span>
      </div>
      <SearchBox />
      <div className="topbar-end">
        <button
          type="button"
          className="icon-button"
          aria-label={`Theme: ${THEME_LABEL[theme.theme]}`}
          title={`Theme: ${THEME_LABEL[theme.theme]} (click to change)`}
          onClick={theme.cycle}
        >
          <Icon name={theme.theme} />
        </button>
      </div>
    </header>
  )
}

function SearchBox() {
  const { navigate } = useRouter()
  const [query, setQuery] = useState('')
  const input = useRef<HTMLInputElement>(null)

  // "/" (or Cmd/Ctrl+F) jumps to search from anywhere.
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      const find = (e.metaKey || e.ctrlKey) && !e.altKey && e.key.toLowerCase() === 'f'
      const slash = e.key === '/' && !e.metaKey && !e.ctrlKey && !e.altKey && !isEditable(e.target)
      if (find || slash) {
        e.preventDefault()
        input.current?.focus()
        input.current?.select()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  function submit(e: FormEvent) {
    e.preventDefault()
    const q = query.trim()
    if (q) navigate({ view: 'search', query: q })
  }

  return (
    <form role="search" className="search" onSubmit={submit}>
      <Icon name="search" size={16} />
      <input
        ref={input}
        type="search"
        aria-label="Search"
        placeholder="Search Songs, Artists, Albums, Styles…  /"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Escape') e.currentTarget.blur()
        }}
        autoComplete="off"
        spellCheck={false}
      />
    </form>
  )
}

const TABS: [Route, string][] = [
  [{ view: 'home' }, 'Home'],
  [{ view: 'artists' }, 'Artists'],
  [{ view: 'albums' }, 'Albums'],
  [{ view: 'genres' }, 'Genres'],
  [{ view: 'styles' }, 'Styles'],
  [{ view: 'playlists' }, 'Playlists'],
  [{ view: 'files' }, 'Files'],
  [{ view: 'crate' }, 'Housekeeping'],
]

/** Which tab an entity page belongs under. */
const TAB_OF: Partial<Record<Route['view'], Route['view']>> = {
  artist: 'artists',
  album: 'albums',
  genre: 'genres',
  style: 'styles',
  playlist: 'playlists',
}

export function Tabs() {
  const { route } = useRouter()
  const active = TAB_OF[route.view] ?? route.view
  return (
    <nav className="tabs" aria-label="Library">
      {TABS.map(([to, label]) => (
        <Link
          key={to.view}
          to={to}
          className="tab"
          aria-current={active === to.view ? 'page' : undefined}
        >
          {label}
        </Link>
      ))}
    </nav>
  )
}

export function PlaylistsSidebar({ open }: { open: boolean }) {
  return (
    <aside id={LEFT_SIDEBAR_ID} className="sidebar sidebar-left" aria-label="Playlists" hidden={!open}>
      <h2 className="sidebar-heading">Playlists</h2>
      <PlaylistsPanel />
    </aside>
  )
}

export function NowPlayingSidebar({ player, open }: { player: Player; open: boolean }) {
  const song = player.nowPlaying
  const queued = player.queue.entries.length
  return (
    <aside id={RIGHT_SIDEBAR_ID} className="sidebar sidebar-right" aria-label="Now playing and Queue" hidden={!open}>
      <section className="now-playing-details" aria-label="Now playing">
        <h2 className="sidebar-heading">Now playing</h2>
        {song ? (
          <>
            <div className="artwork" aria-hidden="true" />
            <div className="np-title">{songName(song)}</div>
            {song.artist && (
              <div>
                <Link to={{ view: 'artist', name: song.artist }}>{song.artist}</Link>
              </div>
            )}
            <div className="muted small np-path" title={song.relPath}>
              {song.relPath}
            </div>
          </>
        ) : (
          <p className="muted small">Nothing playing.</p>
        )}
      </section>
      <section aria-label="Queue">
        <h2 className="sidebar-heading">Queue</h2>
        <p className="muted small">
          {queued === 0 ? 'The Queue is empty.' : `${queued} ${queued === 1 ? 'Song' : 'Songs'} in the Queue.`}
        </p>
        <SaveQueueButton empty={queued === 0} />
      </section>
    </aside>
  )
}

export function PlayerBar({ player, right }: { player: Player; right: Toggle }) {
  const { queue, nowPlaying } = player
  const playing = queue.status === 'playing' || queue.status === 'downloading'
  const empty = queue.entries.length === 0
  return (
    <footer className="player-bar" aria-label="Player">
      <div className="player-now">
        {nowPlaying ? (
          <>
            <div className="artwork small" aria-hidden="true" />
            <div className="ell">
              <div className="ell">{songName(nowPlaying)}</div>
              {nowPlaying.artist && (
                <div className="ell small">
                  <Link to={{ view: 'artist', name: nowPlaying.artist }} className="jump muted">
                    {nowPlaying.artist}
                  </Link>
                </div>
              )}
            </div>
          </>
        ) : (
          <span className="muted">Nothing playing</span>
        )}
      </div>
      <div className="player-controls">
        <button
          type="button"
          className="icon-button"
          aria-label="Previous"
          title="Previous"
          disabled={empty}
          onClick={player.previous}
        >
          <Icon name="previous" />
        </button>
        <button
          type="button"
          className="play-button"
          aria-label={playing ? 'Pause' : queue.status === 'paused' ? 'Resume' : 'Play'}
          title={playing ? 'Pause' : queue.status === 'paused' ? 'Resume' : 'Play'}
          disabled={empty}
          onClick={player.togglePause}
        >
          <Icon name={playing ? 'pause' : 'play'} size={20} />
        </button>
        <button type="button" className="icon-button" aria-label="Next" title="Next" disabled={empty} onClick={player.next}>
          <Icon name="next" />
        </button>
      </div>
      <div className="player-end">
        <button
          type="button"
          className="pill"
          aria-expanded={right.open}
          aria-controls={RIGHT_SIDEBAR_ID}
          onClick={right.toggle}
        >
          <Icon name="sidebarRight" size={16} />
          Queue
        </button>
      </div>
    </footer>
  )
}
