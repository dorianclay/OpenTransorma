// The right sidebar (issues #7, #130): two tabs, Details (the Song playing now:
// artwork, its Artists, Album, Genres and Styles as jump-links, its Tags and its
// file) and the Queue, its label counting the Songs in it.
import { useEffect, useRef, useState } from 'react'
import type { KeyboardEvent } from 'react'
import * as api from '../api'
import type { SongDetails, SongRow } from '../api'
import { useArtworkVersion } from '../browse/artwork'
import { parentFolder } from '../folder'
import { itemMenu } from '../menus/items'
import type { Player } from '../player'
import { songName } from '../player'
import type { Route } from '../routes'
import { Link } from '../router'
import { SaveQueueButton } from '../playlists/Panels'
import { concerns, useSongsChanged } from '../songsChanged'
import { QueueList } from './QueueList'
import type { RightTab } from './rightSidebar'
import { queueTabLabel } from './rightSidebar'
import { RIGHT_SIDEBAR_ID } from './Shell'

const TAB_ORDER: readonly RightTab[] = ['details', 'queue']
const tabId = (tab: RightTab) => `${RIGHT_SIDEBAR_ID}-tab-${tab}`
const panelId = (tab: RightTab) => `${RIGHT_SIDEBAR_ID}-panel-${tab}`

/** The right sidebar. Only the chosen tab's panel is drawn. */
export function NowPlayingSidebar({
  player,
  open,
  tab,
  onTab,
}: {
  player: Player
  open: boolean
  tab: RightTab
  onTab: (tab: RightTab) => void
}) {
  const queued = player.queue.entries.length
  const tabRefs = useRef(new Map<RightTab, HTMLButtonElement>())
  const labels: Record<RightTab, string> = { details: 'Details', queue: queueTabLabel(queued) }

  // Left/Right (and Home/End) move between the tabs, as in any tab list.
  function onKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    const at = TAB_ORDER.indexOf(tab)
    const n = TAB_ORDER.length
    const keys: Record<string, number> = { ArrowRight: (at + 1) % n, ArrowLeft: (at + n - 1) % n, Home: 0, End: n - 1 }
    const to = keys[e.key]
    if (to === undefined) return
    e.preventDefault()
    onTab(TAB_ORDER[to])
    tabRefs.current.get(TAB_ORDER[to])?.focus()
  }

  return (
    <aside id={RIGHT_SIDEBAR_ID} className="sidebar sidebar-right" aria-label="Details and queue" hidden={!open}>
      <div className="sidebar-tabs" role="tablist" aria-label="Details and queue" onKeyDown={onKeyDown}>
        {TAB_ORDER.map((t) => (
          <button
            key={t}
            ref={(el) => {
              if (el) tabRefs.current.set(t, el)
              else tabRefs.current.delete(t)
            }}
            type="button"
            role="tab"
            id={tabId(t)}
            className="sidebar-tab"
            aria-selected={tab === t}
            aria-controls={panelId(t)}
            tabIndex={tab === t ? 0 : -1}
            onClick={() => onTab(t)}
          >
            {labels[t]}
          </button>
        ))}
      </div>
      {tab === 'details' ? (
        <section
          id={panelId('details')}
          role="tabpanel"
          aria-labelledby={tabId('details')}
          className="now-playing-details scroll"
        >
          {player.nowPlaying ? (
            <NowPlayingDetails song={player.nowPlaying} downloading={player.queue.status === 'downloading'} />
          ) : (
            <p className="muted small">Nothing playing.</p>
          )}
        </section>
      ) : (
        <section id={panelId('queue')} role="tabpanel" aria-labelledby={tabId('queue')} className="queue">
          {queued === 0 && <p className="muted small">The queue is empty.</p>}
          <SaveQueueButton empty={queued === 0} />
          {queued > 0 && <QueueList player={player} />}
        </section>
      )}
    </aside>
  )
}

/** A Song's details, read again when the Song changes or is edited. */
function useSongDetails(id: string): SongDetails | null {
  const [details, setDetails] = useState<SongDetails | null>(null)
  const [edits, setEdits] = useState(0)
  useSongsChanged((changed) => concerns(changed, id) && setEdits((n) => n + 1))
  useEffect(() => {
    let live = true
    api.songDetails(id).then(
      (d) => live && setDetails(d ?? null),
      () => live && setDetails(null),
    )
    return () => {
      live = false
    }
  }, [id, edits])
  return details?.song.id === id ? details : null
}

/**
 * The artwork embedded in a Song's file, as an object URL, or null. Read again when
 * its cover changes, the old one staying until the new one is read.
 */
function useArtwork(id: string): string | null {
  const [art, setArt] = useState<{ id: string; url: string | null } | null>(null)
  const version = useArtworkVersion(id)
  // The URL on screen, revoked once replaced or unmounted.
  const shown = useRef<string | null>(null)
  useEffect(() => {
    let live = true
    api.songArtwork(id).then(
      (bytes) => {
        if (!live) return
        if (shown.current) URL.revokeObjectURL(shown.current)
        shown.current = bytes && bytes.byteLength > 0 ? URL.createObjectURL(new Blob([bytes])) : null
        setArt({ id, url: shown.current })
      },
      () => {},
    )
    return () => {
      live = false
    }
  }, [id, version])
  useEffect(
    () => () => {
      if (shown.current) URL.revokeObjectURL(shown.current)
    },
    [],
  )
  return art?.id === id ? art.url : null
}

function Links({ label, plural, values, to }: { label: string; plural: string; values: string[]; to: (v: string) => Route }) {
  if (values.length === 0) return null
  return (
    <>
      <dt>{values.length === 1 ? label : plural}</dt>
      <dd>
        {values.map((v, i) => (
          <span key={v}>
            {i > 0 && ', '}
            <Link to={to(v)}>{v}</Link>
          </span>
        ))}
      </dd>
    </>
  )
}

function NowPlayingDetails({ song, downloading }: { song: SongRow; downloading: boolean }) {
  const details = useSongDetails(song.id)
  const artwork = useArtwork(song.id)
  const artists = details ? details.artists : song.artist ? [song.artist] : []
  const folder = parentFolder(song.relPath)
  // On what stands for the Song itself; its Artists, Album, Genres and Styles have their own.
  const onContextMenu = itemMenu({ kind: 'song', id: song.id, row: song, playing: true })

  return (
    <>
      {artwork ? (
        <img className="artwork" src={artwork} alt={`Artwork of ${songName(song)}`} onContextMenu={onContextMenu} />
      ) : (
        <div className="artwork" aria-hidden="true" onContextMenu={onContextMenu} />
      )}
      <div onContextMenu={onContextMenu}>
        <Link to={{ view: 'song', id: song.id }} className="np-title jump" menu={false}>
          {songName(song)}
        </Link>
      </div>
      {downloading && <div className="muted small">Downloading…</div>}
      <dl className="np-facts">
        <Links label="Artist" plural="Artists" values={artists} to={(name) => ({ view: 'artist', name })} />
        {details?.album && (
          <>
            <dt>Album</dt>
            <dd>
              <Link to={{ view: 'album', artist: details.album.albumArtist, title: details.album.title }}>
                {details.album.title}
              </Link>
            </dd>
          </>
        )}
        <Links label="Genre" plural="Genres" values={details?.genres ?? []} to={(name) => ({ view: 'genre', name })} />
        <Links label="Style" plural="Styles" values={details?.styles ?? []} to={(name) => ({ view: 'style', name })} />
        <dt>File</dt>
        <dd className="np-path" title={song.relPath} onContextMenu={onContextMenu}>
          <Link to={{ view: 'files', folder: folder || undefined }}>{song.relPath}</Link>
          {song.cloudOnly && <span className="muted"> (cloud-only)</span>}
        </dd>
      </dl>
      {details && details.tags.length > 0 && (
        <details className="np-tags">
          <summary className="small">Tag details</summary>
          <dl>
            {details.tags.map((t) => (
              <div key={t.field}>
                <dt>{t.field}</dt>
                <dd>{t.values.join('; ')}</dd>
              </div>
            ))}
          </dl>
        </details>
      )}
    </>
  )
}
