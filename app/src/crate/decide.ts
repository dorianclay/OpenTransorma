// Recording decisions with their toasts (#128): Accept link and Reject link in the Crate,
// Unlink on a Song page. Each toast has Undo (`recordings::undo`), which puts the
// grouping (and a Crate suggestion) back as it was.
import type { SongRow } from '../api'
import { showToast } from '../playlists/store'
import { songName } from '../player'
import * as api from './api'
import type { Detail, LinkUndo } from './api'
import type { Fix } from './Rows'

/** A Recording decision's toast, with Undo. */
export function linkToast(message: string, undo: LinkUndo) {
  showToast(message, async () => {
    try {
      await api.undoLink(undo)
    } catch (e) {
      showToast(`Couldn't undo: ${e}`)
    }
  })
}

const quoted = (song: SongRow | undefined) => (song ? `“${songName(song)}”` : 'the Song')

/** **Accept link** or **Reject link**, then its toast with Undo. */
export async function decideLink(
  fix: Fix,
  d: Extract<Detail, { type: 'recordingSuggestion' }>,
  songs: Map<string, SongRow>,
  choice: 'accept' | 'reject',
) {
  let undo: LinkUndo | null = null
  const ok = await fix.run(async () => {
    undo = await (choice === 'accept' ? api.acceptLink : api.rejectLink)(d.song, d.other)
  })
  if (!ok || !undo) return
  const [a, b] = [quoted(songs.get(d.song)), quoted(songs.get(d.other))]
  linkToast(
    choice === 'accept' ? `Linked ${a} and ${b} as one Recording` : `Marked ${a} and ${b} as different Recordings`,
    undo,
  )
}
