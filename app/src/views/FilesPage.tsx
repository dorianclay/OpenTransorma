// Files: a chosen folder and its Songs. Until the Library is wired up, this is
// where the user picks music and starts playback.
import { useEffect, useMemo } from 'react'
import type { FolderListing } from '../folder'
import { breadcrumbs, subfolders } from '../folder'
import type { Player } from '../player'
import { Link } from '../router'
import { useRouter } from '../routes'
import { Icon } from '../shell/Icon'
import { SongTable } from './SongTable'

export function FilesPage({ folder: wanted, listing, player }: { folder?: string; listing: FolderListing; player: Player }) {
  const { navigate } = useRouter()
  const { root, folder, songs, scanning, error, list } = listing

  // Opening a folder link (or going back to one) lists that folder.
  useEffect(() => {
    if (wanted && wanted !== folder) list(wanted)
  }, [wanted, folder, list])

  const folders = useMemo(() => (folder ? subfolders(folder, songs) : []), [folder, songs])

  async function chooseFolder() {
    const picked = await listing.choose()
    if (picked) navigate({ view: 'files', folder: picked })
  }

  return (
    <section className="page-body files">
      <div className="files-head">
        <h1 className="page-title">Files</h1>
        <button type="button" className="button" onClick={chooseFolder}>
          Choose folder…
        </button>
      </div>

      {root && folder && (
        <nav aria-label="Folder" className="crumbs">
          {breadcrumbs(root, folder).map((crumb, i, all) => (
            <span key={crumb.path}>
              {i > 0 && <span className="muted"> › </span>}
              {i === all.length - 1 ? (
                <span aria-current="location">{crumb.name}</span>
              ) : (
                <Link to={{ view: 'files', folder: crumb.path }}>{crumb.name}</Link>
              )}
            </span>
          ))}
        </nav>
      )}

      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}

      {folders.length > 0 && !scanning && (
        <ul className="folder-chips" aria-label="Folders">
          {folders.map((f) => (
            <li key={f.path}>
              <Link to={{ view: 'files', folder: f.path }} className="chip">
                <Icon name="folder" size={16} />
                {f.name}
              </Link>
            </li>
          ))}
        </ul>
      )}

      {scanning ? (
        <p className="empty muted">Scanning…</p>
      ) : songs.length > 0 ? (
        <SongTable
          songs={songs}
          label="Songs"
          folder={folder}
          currentPath={player.status.path}
          onPlay={player.play}
        />
      ) : folder ? (
        <p className="empty muted">No audio files in this folder.</p>
      ) : (
        <p className="empty muted">Choose a folder to list its Songs.</p>
      )}
    </section>
  )
}
