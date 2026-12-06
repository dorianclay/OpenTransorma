// The pieces around every view: the top bar (history, search, theme), the
// tabs, the two sidebars that open and close, and the player bar.
import type { Player } from '../player'
import { songName } from '../player'
import type { Route } from '../routes'
import { Link } from '../router'
import { useRouter } from '../routes'
import { CrateBadge } from '../crate/Badge'
import { PlaylistsPanel } from '../playlists/Panels'
import { SearchBox } from '../search/SearchBox'
import type { ThemeChoice } from '../theme'
import { THEME_LABEL } from '../theme'
import { Icon } from './Icon'
import { RepeatButton, SeekBar, ShuffleButton, VolumeControl } from './PlayerControls'

export const LEFT_SIDEBAR_ID = 'sidebar-playlists'
export const RIGHT_SIDEBAR_ID = 'sidebar-now-playing'

type Toggle = { open: boolean; toggle: () => void }

export function TopBar({ left, theme }: { left: Toggle; theme: { theme: ThemeChoice; cycle: () => void } }) {
  const { back, forward, canGoBack, canGoForward, navigate } = useRouter()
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
          aria-label="Settings"
          title="Settings"
          onClick={() => navigate({ view: 'settings' })}
        >
          <Icon name="settings" />
        </button>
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
          {to.view === 'crate' && <CrateBadge />}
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
      <div className="player-center">
        <div className="player-controls">
          <ShuffleButton player={player} />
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
          <RepeatButton player={player} />
        </div>
        <SeekBar player={player} />
      </div>
      <div className="player-end">
        <VolumeControl player={player} />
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
