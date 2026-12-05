// The right sidebar (issue #7): the Song playing now — artwork, its Artists,
// Album, Genres and Styles as jump-links, its Tags and its file — then the Queue.
import { useEffect, useRef, useState } from 'react'
import * as api from '../api'
import type { SongDetails, SongRow } from '../api'
import { useArtworkVersion } from '../browse/artwork'
import { parentFolder } from '../folder'
import type { Player } from '../player'
import { songName } from '../player'
import type { Route } from '../routes'
import { Link } from '../router'
import { SaveQueueButton } from '../playlists/Panels'
import { concerns, useSongsChanged } from '../songsChanged'
import { QueueList } from './QueueList'
import { RIGHT_SIDEBAR_ID } from './Shell'

export function NowPlayingSidebar({ player, open }: { player: Player; open: boolean }) {
  const queued = player.queue.entries.length
  return (
    <aside id={RIGHT_SIDEBAR_ID} className="sidebar sidebar-right" aria-label="Now playing and Queue" hidden={!open}>
      <section className="now-playing-details scroll" aria-label="Now playing">
        <h2 className="sidebar-heading">Now playing</h2>
        {player.nowPlaying ? (
          <NowPlayingDetails song={player.nowPlaying} downloading={player.queue.status === 'downloading'} />
        ) : (
          <p className="muted small">Nothing playing.</p>
        )}
      </section>
      <section className="queue" aria-label="Queue">
        <h2 className="sidebar-heading">Queue</h2>
        <p className="muted small">
          {queued === 0 ? 'The Queue is empty.' : `${queued} ${queued === 1 ? 'Song' : 'Songs'} in the Queue.`}
        </p>
        <SaveQueueButton empty={queued === 0} />
        {queued > 0 && <QueueList player={player} />}
      </section>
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

  return (
    <>
      {artwork ? (
        <img className="artwork" src={artwork} alt={`Artwork of ${songName(song)}`} />
      ) : (
        <div className="artwork" aria-hidden="true" />
      )}
      <div>
        <Link to={{ view: 'song', id: song.id }} className="np-title jump">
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
        <dd className="np-path" title={song.relPath}>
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
