// The pieces around every view: the top bar (history, search, Settings), the
// tabs, the two sidebars that open and close, and the player bar.
import type { Player } from '../player'
import { songName } from '../player'
import type { Route } from '../routes'
import { Link } from '../router'
import { useRouter } from '../routes'
import { useOpenSong } from '../browse/openSong'
import { CrateBadge } from '../crate/Badge'
import { useLastfm } from '../lastfm/store'
import { itemMenu } from '../menus/items'
import { PlaylistsPanel } from '../playlists/Panels'
import { SearchBox } from '../search/SearchBox'
import { Icon } from './Icon'
import { PlayerArtwork } from './PlayerArtwork'
import { formatDuration } from '../format'
import { Waveform, useSeek } from './waveformPrototype/Waveform'
import { useProto } from './waveformPrototype/store'
import { RepeatButton, SeekBar, ShuffleButton, VolumeControl } from './PlayerControls'

export const LEFT_SIDEBAR_ID = 'sidebar-playlists'
export const RIGHT_SIDEBAR_ID = 'sidebar-now-playing'

type Toggle = { open: boolean; toggle: () => void }

/**
 * History and the Playlists toggle on the left, Settings and the right sidebar's
 * toggle on the right, and search filling everything between (no app name: the
 * window title has it).
 */
export function TopBar({ left, right }: { left: Toggle; right: Toggle }) {
  const { back, forward, canGoBack, canGoForward, navigate } = useRouter()
  // Until it is fixed, unlike the toast (docs/spec/lastfm.md).
  const needsUser = Boolean(useLastfm()?.problem)
  const settingsLabel = needsUser ? 'Settings, Last.fm needs attention' : 'Settings'
  return (
    <header className="topbar">
      <div className="topbar-start">
        <button
          type="button"
          className="icon-button"
          aria-label="Playlists sidebar"
          aria-expanded={left.open}
          aria-controls={LEFT_SIDEBAR_ID}
          title={left.open ? 'Hide playlists' : 'Show playlists'}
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
      </div>
      <SearchBox />
      <div className="topbar-end">
        <button
          type="button"
          className="icon-button settings-button"
          aria-label={settingsLabel}
          title={settingsLabel}
          onClick={() => navigate({ view: 'settings' })}
        >
          <Icon name="settings" />
          {needsUser && <span className="attention-dot" />}
        </button>
        <button
          type="button"
          className="icon-button"
          aria-label="Details and queue sidebar"
          aria-expanded={right.open}
          aria-controls={RIGHT_SIDEBAR_ID}
          title={right.open ? 'Hide details and queue' : 'Show details and queue'}
          onClick={right.toggle}
        >
          <Icon name="sidebarRight" />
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
  import: 'files',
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

/**
 * The player bar. Its Queue button opens the right sidebar on the Queue tab, or
 * closes it when it already shows the Queue (`queueShown`).
 */
export function PlayerBar({
  player,
  queueShown,
  toggleQueue,
}: {
  player: Player
  queueShown: boolean
  toggleQueue: () => void
}) {
  const { queue, nowPlaying } = player
  const openSong = useOpenSong()
  const playing = queue.status === 'playing' || queue.status === 'downloading'
  const empty = queue.entries.length === 0
  // PROTOTYPE (#180): the same parts, laid out four ways.
  const { variant } = useProto()
  const seek = useSeek(player)
  const now = (
      <div
        className="player-now"
        onContextMenu={nowPlaying ? itemMenu({ kind: 'song', id: nowPlaying.id, row: nowPlaying, playing: true }) : undefined}
      >
        {nowPlaying ? (
          <>
            {/* The artwork and title open the Song: its Album with it highlighted, else its page. */}
            <PlayerArtwork song={nowPlaying} onOpen={() => void openSong(nowPlaying.id)} />
            <div className="ell">
              <button
                type="button"
                className="ell player-title"
                title={`Show “${songName(nowPlaying)}”`}
                onClick={() => void openSong(nowPlaying.id)}
              >
                {songName(nowPlaying)}
              </button>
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
  )
  const controls = (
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
  )
  const end = (
      <div className="player-end">
        <VolumeControl player={player} />
        <button
          type="button"
          className="icon-button"
          aria-label="Queue"
          aria-expanded={queueShown}
          aria-controls={RIGHT_SIDEBAR_ID}
          title={queueShown ? 'Hide the queue' : 'Show the queue'}
          onClick={toggleQueue}
        >
          <Icon name="queue" />
        </button>
      </div>
  )
  const elapsed = <span className="small muted time">{formatDuration(seek.shown)}</span>
  const total = <span className="small muted time">{formatDuration(seek.duration)}</span>
  const wave = <Waveform player={player} seek={seek} />
  if (variant === 'A')
    return (
      <footer className="player-bar wf-a" aria-label="Player">
        {now}
        <div className="player-center">
          {controls}
          <div className="seek">{elapsed}{wave}{total}</div>
        </div>
        {end}
      </footer>
    )
  if (variant === 'B')
    return (
      <footer className="wf-b-footer" aria-label="Player">
        {wave}
        <div className="player-bar">
          {now}
          <div className="player-center">
            <div className="player-controls">{elapsed}{controls}{total}</div>
          </div>
          {end}
        </div>
      </footer>
    )
  if (variant === 'C')
    return (
      <footer className="player-bar wf-c" aria-label="Player">
        {now}
        {controls}
        <div className="seek">{elapsed}{wave}{total}</div>
        {end}
      </footer>
    )
  return (
    <footer className="player-bar" aria-label="Player">
      {now}
      <div className="player-center">
        {controls}
        <SeekBar player={player} />
      </div>
      {end}
    </footer>
  )
}
