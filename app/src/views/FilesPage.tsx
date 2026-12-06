// Files: the Library's root folder as a tree, straight from the Library Database
// (views/FileTree.tsx). Opened with a `folder` or `song` (a jump-link, Show in Files in
// the Housekeeping Crate), it expands down to it and highlights it.
import { useEffect, useState } from 'react'
import * as api from '../api'
import type { Library } from '../library'
import type { Player } from '../player'
import { SongRowMenu } from '../browse/SongList'
import type { RowMenuAt } from '../browse/SongList'
import { useRouter } from '../routes'
import { ActivityIndicator, RescanButton } from '../shell/LibraryStatus'
import { FileTree } from './FileTree'
import type { RevealTarget } from './FileTree'

/** Where `song` is in the tree, once known (null if it isn't in the Library). */
function useSongPosition(song: string | undefined): RevealTarget | null {
  const [found, setFound] = useState<{ song: string; at: RevealTarget | null } | null>(null)
  useEffect(() => {
    if (!song) return
    let live = true
    api.filePosition(song).then(
      (at) => live && setFound({ song, at: at && { ...at, song } }),
      () => live && setFound({ song, at: null }),
    )
    return () => {
      live = false
    }
  }, [song])
  return song && found?.song === song ? found.at : null
}

export function FilesPage({
  folder,
  song,
  library,
  player,
}: {
  folder?: string
  song?: string
  library: Library
  player: Player
}) {
  const { navigate } = useRouter()
  const { status } = library
  const libraryKey = status.state === 'open' ? status.libraryId : null
  const [menu, setMenu] = useState<RowMenuAt | null>(null)
  const songAt = useSongPosition(song)
  const [folderAt] = useState<RevealTarget | null>(() => (folder !== undefined ? { folder } : null))

  async function chooseRootFolder() {
    if (await library.chooseRootFolder()) navigate({ view: 'files' })
  }

  return (
    <section className="page-body files">
      <div className="files-head">
        <h1 className="page-title">Files</h1>
        <RescanButton status={status} onRescan={library.rescan} />
        <button type="button" className="button" onClick={chooseRootFolder}>
          {libraryKey ? 'Change Root Folder…' : 'Choose Root Folder…'}
        </button>
      </div>

      <ActivityIndicator status={status} progress={library.progress} />

      {/* Reserved: the drop area for importing files goes here (the Import ticket). */}

      {library.error && (
        <p role="alert" className="error">
          {library.error}
        </p>
      )}

      {!libraryKey ? (
        <p className="empty muted">
          {status.state === 'starting' || status.state === 'opening'
            ? 'Opening your Library…'
            : 'Choose the Root Folder where your music lives. Your files stay where they are.'}
        </p>
      ) : (
        <FileTree
          key={libraryKey}
          libraryId={libraryKey}
          currentId={player.nowPlaying?.id ?? null}
          onPlay={player.playFolder}
          onRowMenu={(songs, at) => setMenu({ songs, at })}
          reveal={songAt ?? folderAt}
        />
      )}
      {menu && <SongRowMenu menu={menu} onClose={() => setMenu(null)} />}
    </section>
  )
}
