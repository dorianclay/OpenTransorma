// A Song's page: its header with jump-links to its Artists and Album, every Album
// its Recording appears on, where its file is, and its Tag details. Any Song has a
// page, a cloud-only one whose Tags haven't been read included.
import { useCallback, useState } from 'react'
import * as api from '../api'
import type { SongRow } from '../api'
import { parentFolder } from '../folder'
import { formatDuration } from '../format'
import { songName } from '../player'
import { addToCrate } from '../crate/addToCrate'
import { AddToPlaylistMenu } from '../playlists/AddToPlaylist'
import { showToast } from '../playlists/store'
import { Link } from '../router'
import type { Route } from '../routes'
import { editTags } from '../tags/open'
import { CloudBadge } from '../views/SongTable'
import * as browse from './api'
import { useLoad } from './load'
import { Hero, Shelf } from './tiles'

const STATUS: Record<SongRow['status'], string> = {
  present: '',
  missing: 'Missing: its file can no longer be found.',
  unresolved: 'Unresolved: more than one file could be this Song.',
  unimportable: "Unimportable: its file couldn't be read.",
}

function Links({ values, to }: { values: string[]; to: (v: string) => Route }) {
  return values.map((v, i) => (
    <span key={v}>
      {i > 0 && ', '}
      <Link to={to(v)}>{v}</Link>
    </span>
  ))
}

export function SongPage({ id }: { id: string }) {
  const load = useCallback(() => browse.songView(id), [id])
  const { data: view, loading, error } = useLoad(load)
  const [adding, setAdding] = useState<{ x: number; y: number } | null>(null)

  if (!view) {
    return (
      <section className="page-body">
        <h1 className="page-title">Song</h1>
        {error ? (
          <p role="alert" className="error">
            {error}
          </p>
        ) : (
          !loading && <p className="empty muted">This Song isn't in your Library.</p>
        )}
      </section>
    )
  }

  const { details, appearsOn, copies } = view
  const { song } = details
  const unread = song.tagsState === 'pending'
  const folder = parentFolder(song.relPath)

  async function queue(what: 'next' | 'add') {
    try {
      await (what === 'next' ? api.queuePlayNext([id]) : api.queueAdd([id]))
    } catch (e) {
      showToast(`Couldn't queue ${songName(song)}: ${e}`)
    }
  }

  return (
    <section className="page-body">
      <Hero
        kind="Song"
        title={songName(song)}
        cover={song.id}
        meta={
          <>
            <Links values={details.artists} to={(name) => ({ view: 'artist', name })} />
            {details.album && (
              <>
                {details.artists.length > 0 && ' · '}
                <Link to={{ view: 'album', artist: details.album.albumArtist, title: details.album.title }}>
                  {details.album.title}
                </Link>
              </>
            )}
            {song.durationMs !== null && ` · ${formatDuration(song.durationMs)}`}
          </>
        }
      >
        <button type="button" className="button" onClick={() => queue('next')}>
          Play next
        </button>
        <button type="button" className="button" onClick={() => queue('add')}>
          Add to Queue
        </button>
        <button type="button" className="button" onClick={(e) => setAdding({ x: e.clientX, y: e.clientY })}>
          Add to Playlist…
        </button>
        <button type="button" className="button" onClick={() => editTags([id])}>
          Edit tags
        </button>
        <button type="button" className="button" onClick={() => addToCrate([id])}>
          Add to Housekeeping Crate…
        </button>
      </Hero>

      {unread && (
        <p className="muted">
          Its Tags haven't been read yet, so it shows its file name and isn't under any Artist, Album, Genre or Style.
          They are read when it is played.
        </p>
      )}

      <Shelf title="Appears on" kind="album" tiles={appearsOn} />

      <section className="shelf" aria-label="Details">
        <h2 className="shelf-title">Details</h2>
        <dl className="song-facts">
          {details.genres.length > 0 && (
            <>
              <dt>{details.genres.length === 1 ? 'Genre' : 'Genres'}</dt>
              <dd>
                <Links values={details.genres} to={(name) => ({ view: 'genre', name })} />
              </dd>
            </>
          )}
          {details.styles.length > 0 && (
            <>
              <dt>{details.styles.length === 1 ? 'Style' : 'Styles'}</dt>
              <dd>
                <Links values={details.styles} to={(name) => ({ view: 'style', name })} />
              </dd>
            </>
          )}
          <dt>File</dt>
          <dd className="song-path">
            <Link to={{ view: 'files', folder: folder || undefined }}>{song.relPath}</Link>
            {song.cloudOnly && <CloudBadge />}
          </dd>
          {STATUS[song.status] && (
            <>
              <dt>Status</dt>
              <dd>{STATUS[song.status]}</dd>
            </>
          )}
        </dl>
      </section>

      {copies.length > 0 && (
        <section className="shelf" aria-label="Other copies">
          <h2 className="shelf-title">Other copies of this Recording</h2>
          <ul className="song-copies">
            {copies.map((c) => (
              <li key={c.id}>
                <Link to={{ view: 'song', id: c.id }}>{songName(c)}</Link>
                <span className="muted"> · {c.relPath}</span>
              </li>
            ))}
          </ul>
        </section>
      )}

      {details.tags.length > 0 && (
        <section className="shelf" aria-label="Tag details">
          <h2 className="shelf-title">Tag details</h2>
          <dl className="song-facts song-tags">
            {details.tags.map((t) => (
              <div key={t.field}>
                <dt>{t.field}</dt>
                <dd>{t.values.join('; ')}</dd>
              </div>
            ))}
          </dl>
        </section>
      )}

      {adding && <AddToPlaylistMenu songs={[id]} at={adding} onClose={() => setAdding(null)} />}
    </section>
  )
}
