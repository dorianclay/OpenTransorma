// **Add to Housekeeping Crate…** (#110), from any Song row menu and the Song page: asks
// for an optional note, then adds the Songs to the Crate as "Added by you" items.
import { createElement } from 'react'
import { openDialog, showToast } from '../playlists/store'
import * as api from './api'
import { NoteDialog } from './Dialogs'
import { plural } from './kinds'

export function addToCrate(songs: string[]) {
  if (songs.length === 0) return
  openDialog((close) =>
    createElement(NoteDialog, {
      title: songs.length === 1 ? 'Add to housekeeping crate' : `Add ${plural(songs.length, 'song')} to housekeeping crate`,
      action: 'Add',
      close,
      onSubmit: async (note: string) => {
        const added = await api.addByHand(songs, note)
        showToast(`Added ${plural(added ?? songs.length, 'song')} to the housekeeping crate`)
      },
    }),
  )
}
