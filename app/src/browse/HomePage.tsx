// Home: artwork-forward shelves of what is new, what was played lately, and the
// biggest Genres.
import { Link } from '../router'
import * as browse from './api'
import { useLoad } from './load'
import { Shelf } from './tiles'

export function HomePage({ coreVersion }: { coreVersion: string | null }) {
  const { data: home, loading } = useLoad(browse.home)
  const empty = home && !home.recentlyAdded.length && !home.recentlyPlayed.length && !home.genres.length

  return (
    <section className="page-body">
      <h1 className="page-title">Home</h1>
      {home && !empty ? (
        <>
          <Shelf title="Recently added" kind="album" tiles={home.recentlyAdded} />
          <Shelf
            title="Recently played"
            kind="album"
            tiles={home.recentlyPlayed}
            empty="Albums you play will show up here."
          />
          <Shelf title="Genres" kind="genre" tiles={home.genres} />
        </>
      ) : (
        !loading && (
          <p className="empty muted">
            Nothing to browse yet. Open <Link to={{ view: 'files' }}>Files</Link> to choose the Root Folder where your
            music lives; Artists, Albums, Genres and Styles appear here as their Tags are read.
          </p>
        )
      )}
      <p className="muted small">{coreVersion ? `core ${coreVersion}` : 'core not connected'}</p>
    </section>
  )
}
