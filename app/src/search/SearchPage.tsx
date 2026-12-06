// The full results page (Enter in the search box): the Artists, Albums and Songs
// matching the query, and "Did you mean …?" when nothing does. Missing and
// unimportable Songs are listed too, marked the way the Files view marks them.
// Playing a Song replaces the Queue with the Songs listed, started from the search.
import { useCallback, useState } from 'react'
import type { SongRow } from '../api'
import type { Library } from '../library'
import type { Player } from '../player'
import { songName } from '../player'
import { SongRowMenu } from '../browse/SongList'
import { Link } from '../router'
import { useScrollRestore } from '../scroll'
import { ROW_HEIGHT, SongTable } from '../views/SongTable'
import type { Limits } from './api'
import { playSearch } from './api'
import { useSearch } from './useSearch'
import './search.css'

/** How many of each kind the results page shows. */
const PAGE_LIMITS: Limits = { songs: 500, artists: 30, albums: 30 }

/** Rows the Song list shows before it scrolls on its own. */
const VISIBLE_ROWS = 12

export function SearchPage({ query, library, player }: { query: string; library: Library; player: Player }) {
  const libraryKey = library.status.state === 'open' ? library.status.libraryId : null
  const found = useSearch(query, PAGE_LIMITS, { pauseMs: 0, refresh: true, enabled: libraryKey !== null })
  const [error, setError] = useState<string | null>(null)
  const [adding, setAdding] = useState<{ songs: string[]; at: { x: number; y: number } } | null>(null)
  const view = found.view
  const songs = view?.songs
  const rowAt = useCallback((index: number) => songs?.[index], [songs])
  useScrollRestore('page', view !== null || found.error !== null || !libraryKey)

  async function play(index: number, song: SongRow) {
    setError(null)
    try {
      await playSearch(songs?.map((s) => s.id) ?? [], index, query)
    } catch (e) {
      setError(`Couldn't play ${songName(song)}: ${e}`)
    }
  }

  const nothing = view && view.songs.length === 0 && view.artists.items.length === 0 && view.albums.items.length === 0

  return (
    <section className="page-body search-page">
      <h1 className="page-title">Results for “{query}”</h1>
      {(error || found.error) && (
        <p role="alert" className="error">
          {error ?? found.error}
        </p>
      )}
      {!libraryKey ? (
        <p className="empty muted">Open a library to search it.</p>
      ) : !view ? (
        !found.error && <p className="empty muted">Searching…</p>
      ) : nothing ? (
        <div className="empty">
          <p>Nothing in your library matches “{query}”.</p>
          {view.suggestion && (
            <p>
              Did you mean{' '}
              <Link to={{ view: 'search', query: view.suggestion }} className="search-suggestion">
                {view.suggestion}
              </Link>
              ?
            </p>
          )}
        </div>
      ) : (
        <>
          {view.artists.items.length > 0 && (
            <section aria-labelledby="search-artists" className="search-section">
              <h2 id="search-artists" className="search-heading">
                Artists
              </h2>
              <ul className="search-chips">
                {view.artists.items.map((artist) => (
                  <li key={artist.name}>
                    <Link to={{ view: 'artist', name: artist.name }} className="chip">
                      {artist.name}
                    </Link>
                  </li>
                ))}
              </ul>
              {view.artists.more && <More>More artists match.</More>}
            </section>
          )}
          {view.albums.items.length > 0 && (
            <section aria-labelledby="search-albums" className="search-section">
              <h2 id="search-albums" className="search-heading">
                Albums
              </h2>
              <ul className="search-albums">
                {view.albums.items.map((album) => (
                  <li key={`${album.albumArtist}\u001f${album.title}`}>
                    <Link to={{ view: 'album', artist: album.albumArtist, title: album.title }} className="jump">
                      {album.title}
                    </Link>
                    <span className="muted">
                      {' · '}
                      <Link to={{ view: 'artist', name: album.albumArtist }}>{album.albumArtist}</Link>
                    </span>
                  </li>
                ))}
              </ul>
              {view.albums.more && <More>More albums match.</More>}
            </section>
          )}
          {view.songs.length > 0 && (
            <section aria-labelledby="search-songs" className="search-section">
              <h2 id="search-songs" className="search-heading">
                Songs
              </h2>
              <div
                className="search-songs"
                style={{ height: (Math.min(view.songs.length, VISIBLE_ROWS) + 1) * ROW_HEIGHT }}
              >
                <SongTable
                  count={view.songs.length}
                  rowAt={rowAt}
                  label="Songs"
                  currentId={player.nowPlaying?.id ?? null}
                  onPlay={play}
                  onRowMenu={(indexes, at) =>
                    setAdding({ songs: indexes.flatMap((i) => view.songs[i]?.id ?? []), at })
                  }
                />
              </div>
              {view.moreSongs && <More>{`Showing the best ${view.songs.length} songs.`}</More>}
            </section>
          )}
        </>
      )}
      {adding && <SongRowMenu menu={adding} onClose={() => setAdding(null)} />}
    </section>
  )
}

function More({ children }: { children: string }) {
  return <p className="muted small search-more">{children} Add words to narrow the search.</p>
}
