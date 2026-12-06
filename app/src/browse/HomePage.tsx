// Home: artwork-forward shelves of what is new, what was played lately, and the
// biggest Genres. With nothing to browse, it leads to adding a Library instead.
import type { Library } from '../library'
import { useScrollRestore } from '../scroll'
import { AddLibrary } from './AddLibrary'
import * as browse from './api'
import { useLoad } from './load'
import { Shelf } from './tiles'

export function HomePage({ coreVersion, library }: { coreVersion: string | null; library: Library }) {
  const { data: home, loading } = useLoad(browse.home)
  useScrollRestore('page', !loading)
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
        !loading && <AddLibrary library={library} />
      )}
      <p className="muted small">{coreVersion ? `core ${coreVersion}` : 'core not connected'}</p>
    </section>
  )
}
