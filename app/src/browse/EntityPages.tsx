// The Artist, Album, Genre and Style pages. Each opens with a full-width header and
// Play / Shuffle play, which start the Queue from that page (album gain applies when
// it is an Album); double-clicking a Song (or Enter) plays the page from that Song.
import { useCallback, useEffect, useRef } from 'react'
import type { ReactNode } from 'react'
import { formatDuration } from '../format'
import type { Player } from '../player'
import { Link } from '../router'
import { useLookUp } from '../lookup/lookUp'
import { useRouter } from '../routes'
import { useScrollRestore } from '../scroll'
import { editAlbum } from '../tags/open'
import * as browse from './api'
import type { Tagged, Tile } from './api'
import { useLoad, usePaged } from './load'
import { SongList } from './SongList'
import { Chips, Hero, PlayButtons, TileCard } from './tiles'
import { playFrom, songCount } from './util'
import type { TileKind } from './util'

/** A page whose entity has no Songs (any more): its header, and why it is empty. */
function NotFound({ kind, title, loading, error }: { kind: string; title: string; loading: boolean; error: string | null }) {
  return (
    <section className="page-body">
      <Hero kind={kind} title={title} />
      {error ? (
        <p role="alert" className="error">
          {error}
        </p>
      ) : (
        !loading && <p className="empty muted">No songs in your library have this {kind.toLowerCase()}.</p>
      )}
    </section>
  )
}

/** Tiles that wrap onto as many lines as they need. */
function TileWrap({ title, kind, tiles }: { title: string; kind: TileKind; tiles: Tile[] }) {
  if (tiles.length === 0) return null
  return (
    <section className="shelf" aria-label={title}>
      <h2 className="shelf-title">{title}</h2>
      <ul className="tile-wrap">
        {tiles.map((t) => (
          <li key={t.key}>
            <TileCard kind={kind} tile={t} />
          </li>
        ))}
      </ul>
    </section>
  )
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="shelf" aria-label={title}>
      <h2 className="shelf-title">{title}</h2>
      {children}
    </section>
  )
}

// ---- Artist ----

export function ArtistPage({ name, player }: { name: string; player: Player }) {
  const load = useCallback(() => browse.artistView(name), [name])
  const { data: artist, loading, error } = useLoad(load)
  useScrollRestore('page', !loading)
  if (!artist) return <NotFound kind="Artist" title={name} loading={loading} error={error} />

  const source = { kind: 'artist', key: artist.key } as const
  const albums = artist.albums.length + artist.appearsOn.length
  // Play order is the page's: Albums, Albums they appear on, then Singles & Loose
  // Tracks, so the loose tracks are the last Songs.
  const looseStart = artist.songs - artist.looseTracks.length
  const loose = artist.looseTracks

  return (
    <section className="page-body">
      <Hero
        kind="Artist"
        title={artist.name}
        item={{ kind: 'artist', name: artist.name }}
        cover={artist.albums[0]?.cover ?? artist.appearsOn[0]?.cover ?? null}
        meta={[songCount(artist.songs), albums > 0 && `${albums} ${albums === 1 ? 'album' : 'albums'}`]
          .filter(Boolean)
          .join(' · ')}
      >
        <PlayButtons source={source} what={artist.name} />
      </Hero>
      <TileWrap title="Albums" kind="album" tiles={artist.albums} />
      <TileWrap title="Appears on" kind="album" tiles={artist.appearsOn} />
      {loose.length > 0 && (
        <Section title="Singles & loose tracks">
          <SongList
            label="Singles & loose tracks"
            count={loose.length}
            rowAt={(i) => loose[i]}
            player={player}
            maxRows={12}
            onPlay={(i) => playFrom(source, artist.name, looseStart + i, false)}
          />
        </Section>
      )}
    </section>
  )
}

// ---- Album ----

/** `song`: a Song to highlight and scroll into view (opened from search or the player bar). */
export function AlbumPage({
  artist,
  title,
  song,
  player,
}: {
  artist: string
  title: string
  song?: string
  player: Player
}) {
  const load = useCallback(() => browse.albumView(artist, title), [artist, title])
  const { data: album, loading, error } = useLoad(load)
  const { navigate } = useRouter()
  const lookUp = useLookUp()
  // After an edit renames the Album or its Album Artist, follow its Songs to the new
  // Album instead of showing an empty page.
  const shown = useRef<string | null>(null)
  const firstSong = album?.songs[0]?.id ?? null
  useEffect(() => {
    if (firstSong) {
      shown.current = firstSong
      return
    }
    const last = shown.current
    if (loading || album || !last) return
    shown.current = null
    let live = true
    browse.songView(last).then((view) => {
      const moved = view?.details.album
      if (live && moved && (moved.albumArtist !== artist || moved.title !== title)) {
        navigate({ view: 'album', artist: moved.albumArtist, title: moved.title })
      }
    }, () => {})
    return () => {
      live = false
    }
  }, [firstSong, loading, album, artist, title, navigate])
  if (!album) return <NotFound kind="Album" title={title} loading={loading} error={error} />

  const source = { kind: 'album', key: album.key } as const
  const songs = album.songs
  return (
    <section className="page-body files">
      <Hero
        kind={album.isCompilation ? 'Compilation' : 'Album'}
        title={album.title}
        item={{ kind: 'album', artist: album.albumArtist, title: album.title }}
        cover={album.cover}
        meta={
          <>
            <Link to={{ view: 'artist', name: album.albumArtist }}>{album.albumArtist}</Link>
            {[album.year, songCount(songs.length), formatDuration(album.durationMs)]
              .filter((v) => v !== null && v !== '')
              .map((v) => ` · ${v}`)
              .join('')}
          </>
        }
      >
        <PlayButtons source={source} what={album.title} disabled={songs.length === 0} />
        <button type="button" className="button" disabled={songs.length === 0} onClick={() => editAlbum(songs.map((s) => s.id))}>
          Edit album
        </button>
        <button
          type="button"
          className="button"
          disabled={songs.length === 0}
          title="Look up this album's missing tags and cover online"
          onClick={() => lookUp(songs.map((s) => s.id))}
        >
          Look up online…
        </button>
      </Hero>
      <SongList
        label={album.title}
        count={songs.length}
        rowAt={(i) => songs[i]}
        player={player}
        reveal={song}
        onPlay={(i) => playFrom(source, album.title, i, false)}
      />
    </section>
  )
}

// ---- Genre and Style ----

const TAGGED: Record<Tagged, string> = { genre: 'Genre', style: 'Style' }

export function TaggedPage({ kind, name, player }: { kind: Tagged; name: string; player: Player }) {
  const load = useCallback(() => browse.taggedView(kind, name), [kind, name])
  const { data: view, loading, error } = useLoad(load)
  if (!view) return <NotFound kind={TAGGED[kind]} title={name} loading={loading} error={error} />
  return <TaggedSongs kind={kind} view={view} player={player} />
}

function TaggedSongs({ kind, view, player }: { kind: Tagged; view: browse.TaggedView; player: Player }) {
  const { key, name } = view
  // The count comes with the page; the Songs a page at a time.
  const songs = view.songs
  const count = useCallback(async () => songs, [songs])
  const page = useCallback((offset: number, limit: number) => browse.taggedSongs(kind, key, offset, limit), [kind, key])
  const list = usePaged(count, page)
  const source = { kind, key } as const

  return (
    <section className="page-body files">
      <Hero kind={TAGGED[kind]} title={name} item={{ kind, name }} meta={songCount(view.songs)}>
        <PlayButtons source={source} what={name} />
      </Hero>
      <Chips label="Artists" kind="artist" tiles={view.artists} />
      <SongList
        label={name}
        count={list.count}
        rowAt={list.rowAt}
        need={list.need}
        player={player}
        onPlay={(i) => playFrom(source, name, i, false)}
      />
    </section>
  )
}
