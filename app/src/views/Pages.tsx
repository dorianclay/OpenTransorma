// The top-level views and entity pages. Most are placeholders until their
// features land (Browse views, Search, Playlists, the Housekeeping Crate);
// they already have their place in navigation and their page headers.
import type { ReactNode } from 'react'
import { Link } from '../router'

function Page({ title, children }: { title: string; children?: ReactNode }) {
  return (
    <section className="page-body">
      <h1 className="page-title">{title}</h1>
      {children}
    </section>
  )
}

function NotYet({ children }: { children: ReactNode }) {
  return <p className="empty muted">{children}</p>
}

/** Every entity page opens with a full-width header. */
function EntityPage({ kind, title, meta }: { kind: string; title: string; meta?: ReactNode }) {
  return (
    <section className="page-body">
      <header className="hero">
        <div className="hero-art" aria-hidden="true">
          {initials(title)}
        </div>
        <div className="hero-text">
          <div className="hero-kind">{kind}</div>
          <h1>{title}</h1>
          {meta && <div className="hero-meta">{meta}</div>}
        </div>
      </header>
      <NotYet>The {kind.toLowerCase()} page isn't built yet.</NotYet>
    </section>
  )
}

function initials(name: string): string {
  const words = name.split(/\s+/).filter((w) => /\p{L}|\p{N}/u.test(w))
  return words
    .slice(0, 2)
    .map((w) => [...w][0].toUpperCase())
    .join('')
}

export function HomePage({ coreVersion }: { coreVersion: string | null }) {
  return (
    <Page title="Home">
      <p>
        Browsing by Artist, Album, Genre and Style is on its way. For now, open{' '}
        <Link to={{ view: 'files' }}>Files</Link> to choose your Root Folder and play its Songs.
      </p>
      <p className="muted small">{coreVersion ? `core ${coreVersion}` : 'core not connected'}</p>
    </Page>
  )
}

type BrowseView = 'artists' | 'albums' | 'genres' | 'styles' | 'playlists'

const BROWSE: Record<BrowseView, [title: string, what: string]> = {
  artists: ['Artists', 'Artists'],
  albums: ['Albums', 'Albums'],
  genres: ['Genres', 'Genres'],
  styles: ['Styles', 'Styles'],
  playlists: ['Playlists', 'Playlists and Playlist folders'],
}

export function BrowsePage({ view }: { view: BrowseView }) {
  const [title, what] = BROWSE[view]
  return (
    <Page title={title}>
      <NotYet>{what} from your Library will appear here.</NotYet>
    </Page>
  )
}

export function CratePage() {
  return (
    <Page title="Housekeeping Crate">
      <NotYet>Everything in your Library that needs attention will gather here.</NotYet>
    </Page>
  )
}

export function SearchPage({ query }: { query: string }) {
  return (
    <Page title={`Results for “${query}”`}>
      <NotYet>Search isn't built yet.</NotYet>
    </Page>
  )
}

export function ArtistPage({ name }: { name: string }) {
  return <EntityPage kind="Artist" title={name} />
}

export function AlbumPage({ artist, title }: { artist: string; title: string }) {
  return <EntityPage kind="Album" title={title} meta={<Link to={{ view: 'artist', name: artist }}>{artist}</Link>} />
}

export function FacetPage({ kind, name }: { kind: 'Genre' | 'Style'; name: string }) {
  return <EntityPage kind={kind} title={name} />
}

export function SongPage({ id }: { id: string }) {
  return <EntityPage kind="Song" title={id} />
}

export function PlaylistPage({ id }: { id: string }) {
  return <EntityPage kind="Playlist" title={id} />
}
