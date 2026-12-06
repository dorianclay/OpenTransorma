// Where Playlists appear in the shell: the left sidebar, the Playlists tab (cards,
// in PlaylistCards.tsx), and
// Save Queue as Playlist in the right sidebar.
import { useRouter } from '../routes'
import * as playlists from './api'
import { askName } from './ask'
import { PlaylistOverlays } from './Overlays'
import { PlaylistCards } from './PlaylistCards'
import { PlaylistTree } from './PlaylistTree'
import { rememberPlaylist, showToast, useReadOnly } from './store'

/** The left sidebar's contents. Also hosts the toast and dialogs every Playlist control shares. */
export function PlaylistsPanel() {
  return (
    <>
      <PlaylistTree />
      <PlaylistOverlays />
    </>
  )
}

/** The Playlists tab: cards for the top level, or for the folder the route names. */
export function PlaylistsPage() {
  const { route } = useRouter()
  const folder = route.view === 'playlists' ? (route.folder ?? null) : null
  return <PlaylistCards folder={folder} />
}

/** **Save Queue as Playlist**: every entry the Queue shows, in order, as a new Playlist. */
export function SaveQueueButton({ empty }: { empty: boolean }) {
  const { navigate } = useRouter()
  const readOnly = useReadOnly()
  return (
    <button
      type="button"
      className="button"
      disabled={empty || readOnly}
      onClick={() =>
        askName('Save queue as playlist', 'Save', async (name) => {
          const id = await playlists.playlistFromQueue(name)
          rememberPlaylist(id)
          showToast(`Saved the queue as ${name}`)
          navigate({ view: 'playlist', id })
        })
      }
    >
      Save queue as playlist
    </button>
  )
}
