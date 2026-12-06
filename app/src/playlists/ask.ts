// Questions asked in a dialog, as promises.
import { createElement } from 'react'
import * as playlists from './api'
import { DuplicateDialog, NameDialog } from './Overlays'
import { addToPlaylist, openDialog, rememberPlaylist, showToast } from './store'

/** Asks "Already in *name* · Add anyway / Skip" for `total` Songs being added. */
export function askDuplicates(name: string, total: number) {
  return (already: number) =>
    new Promise<'addAnyway' | 'skip' | null>((resolve) => {
      openDialog((close) =>
        createElement(DuplicateDialog, {
          name,
          already,
          total,
          onAnswer: (answer) => {
            close()
            resolve(answer)
          },
        }),
      )
    })
}

/** Adds Songs to a Playlist, asking about Songs already there. */
export function addSongsTo(playlist: { id: string; name: string }, songs: string[]) {
  return addToPlaylist(playlist, songs, askDuplicates(playlist.name, songs.length))
}

/** Asks for a name, then runs `onSubmit` with it (an error keeps the dialog open). */
export function askName(title: string, action: string, onSubmit: (name: string) => Promise<void>, initial = '') {
  openDialog((close) => createElement(NameDialog, { title, action, initial, onSubmit, close }))
}

/** **New Playlist**, holding `songs` if any. Resolves with its id once made. */
export function newPlaylist(songs: string[] = [], folder: string | null = null, onCreated?: (id: string) => void) {
  askName('New playlist', 'Create', async (name) => {
    const id = await playlists.createPlaylist(folder, name, songs)
    rememberPlaylist(id)
    if (songs.length > 0) showToast(`Added ${songs.length} ${songs.length === 1 ? 'song' : 'songs'} to ${name}`)
    onCreated?.(id)
  })
}
