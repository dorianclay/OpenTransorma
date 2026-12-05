// Files: the Library's Root Folder as folders, and every Song in the folder shown
// (subfolders included), straight from the Library Database. Playing a Song
// replaces the Queue with this list, in the order shown.
import { useCallback, useState } from 'react'
import type { SongRow } from '../api'
import { breadcrumbs, subfolder, useFolderSongs } from '../folder'
import type { Library } from '../library'
import type { Player } from '../player'
import { AddToPlaylistMenu } from '../playlists/AddToPlaylist'
import { Link } from '../router'
import { useRouter } from '../routes'
import { Icon } from '../shell/Icon'
import { ActivityIndicator, RescanButton } from '../shell/LibraryStatus'
import { SongTable } from './SongTable'

export function FilesPage({ folder = '', library, player }: { folder?: string; library: Library; player: Player }) {
  const { navigate } = useRouter()
  const { status } = library
  const libraryKey = status.state === 'open' ? status.libraryId : null
  const songs = useFolderSongs(folder, libraryKey)
  const { playFolder } = player
  const onPlay = useCallback((index: number, song: SongRow) => playFolder(folder, index, song), [playFolder, folder])
  const [adding, setAdding] = useState<{ songs: string[]; at: { x: number; y: number } } | null>(null)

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

      {songs.rootName && (
        <nav aria-label="Folder" className="crumbs">
          {breadcrumbs(songs.rootName, folder).map((crumb, i, all) => (
            <span key={crumb.folder}>
              {i > 0 && <span className="muted"> › </span>}
              {i === all.length - 1 ? (
                <span aria-current="location">{crumb.name}</span>
              ) : (
                <Link to={{ view: 'files', folder: crumb.folder || undefined }}>{crumb.name}</Link>
              )}
            </span>
          ))}
        </nav>
      )}

      {(library.error || songs.error) && (
        <p role="alert" className="error">
          {library.error ?? songs.error}
        </p>
      )}

      {songs.subfolders.length > 0 && (
        <ul className="folder-chips" aria-label="Folders">
          {songs.subfolders.map((name) => (
            <li key={name}>
              <Link to={{ view: 'files', folder: subfolder(folder, name) }} className="chip">
                <Icon name="folder" size={16} />
                {name}
              </Link>
            </li>
          ))}
        </ul>
      )}

      {!libraryKey ? (
        <p className="empty muted">
          {status.state === 'starting' || status.state === 'opening'
            ? 'Opening your Library…'
            : 'Choose the Root Folder where your music lives. Your files stay where they are.'}
        </p>
      ) : songs.count > 0 ? (
        <SongTable
          count={songs.count}
          rowAt={songs.rowAt}
          need={songs.need}
          label="Songs"
          folder={folder}
          currentId={player.nowPlaying?.id ?? null}
          onPlay={onPlay}
          onRowMenu={(indexes, at) => setAdding({ songs: indexes.flatMap((i) => songs.rowAt(i)?.id ?? []), at })}
        />
      ) : songs.loading ? (
        <p className="empty muted">Loading…</p>
      ) : (
        <p className="empty muted">No audio files in this folder.</p>
      )}
      {adding && <AddToPlaylistMenu songs={adding.songs} at={adding.at} onClose={() => setAdding(null)} />}
    </section>
  )
}
