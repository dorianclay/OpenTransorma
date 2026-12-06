// What Home shows while there is nothing to browse. With no Library, or an open one
// with no Songs at all, a primary button opens the same Root Folder chooser as Files.
// Once the Library has Songs (even ones whose Tags aren't read yet) it steps aside.
import { useEffect, useState } from 'react'
import * as api from '../api'
import type { Library } from '../library'
import { Link } from '../router'
import { useRouter } from '../routes'

/** How many Songs the open Library has (null until known, or with no open Library). */
function useSongCount(libraryId: string | null): number | null {
  const [count, setCount] = useState<{ for: string; n: number } | null>(null)
  useEffect(() => {
    if (!libraryId) return
    let live = true
    const load = () =>
      api.folderListing('').then(
        (l) => live && setCount({ for: libraryId, n: l.count }),
        () => {},
      )
    load()
    const stop = api.on('songs-changed', load)
    return () => {
      live = false
      stop()
    }
  }, [libraryId])
  return libraryId && count?.for === libraryId ? count.n : null
}

export function AddLibrary({ library }: { library: Library }) {
  const { navigate } = useRouter()
  const { status } = library
  const libraryId = status.state === 'open' ? status.libraryId : null
  const songs = useSongCount(libraryId)

  if (status.state === 'starting' || status.state === 'opening' || status.state === 'leaseHeld') {
    return <p className="empty muted">Opening your library…</p>
  }
  const busy = status.state === 'open' && status.activity.kind !== 'idle'
  if (status.state === 'open' && (busy || songs === null || songs > 0)) {
    return (
      <p className="empty muted">
        Nothing to browse yet. Artists, albums, genres and styles appear here as their tags are read; every file is
        already in <Link to={{ view: 'files' }}>Files</Link>.
      </p>
    )
  }

  async function choose() {
    // The same chooser as Files, which then shows the new Library.
    if (await library.chooseRootFolder()) navigate({ view: 'files' })
  }
  const open = status.state === 'open'
  return (
    <div className="add-library">
      <h2>{open ? 'No music here yet' : 'Add your music'}</h2>
      <p className="muted">
        {open
          ? `No songs were found in ${status.rootFolder}. Choose the folder where your music lives.`
          : 'Choose the root folder where your music lives. Your files stay where they are.'}
      </p>
      {library.error && (
        <p role="alert" className="error">
          {library.error}
        </p>
      )}
      <button type="button" className="button pl-primary" onClick={choose}>
        {open ? 'Change root folder…' : 'Choose root folder…'}
      </button>
    </div>
  )
}
