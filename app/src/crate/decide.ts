// Recording and version decisions with their toasts (#128, #129): Accept link and
// Reject link in the Crate, Unlink and Link a version… on a Song page. Each toast has
// Undo (`recordings::undo`, `versions::undo`), which puts things (and a Crate
// suggestion) back as they were.
import type { SongRow } from '../api'
import { showToast } from '../playlists/store'
import { songName } from '../player'
import * as api from './api'
import type { Detail, LinkUndo, VersionUndo } from './api'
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

/** A version decision's toast, with Undo. */
export function versionToast(message: string, undo: VersionUndo) {
  showToast(message, async () => {
    try {
      await api.undoVersion(undo)
    } catch (e) {
      showToast(`Couldn't undo: ${e}`)
    }
  })
}

/** **Accept link** or **Reject link** for a version suggestion, then its toast with Undo. */
export async function decideVersion(
  fix: Fix,
  d: Extract<Detail, { type: 'versionSuggestion' }>,
  songs: Map<string, SongRow>,
  choice: 'accept' | 'reject',
) {
  let undo: VersionUndo | null = null
  const ok = await fix.run(async () => {
    undo = await (choice === 'accept' ? api.linkVersion : api.unlinkVersion)(d.version, d.original)
  })
  if (!ok || !undo) return
  const [v, o] = [quoted(songs.get(d.version)), quoted(songs.get(d.original))]
  versionToast(
    choice === 'accept' ? `Linked ${v} as a version of ${o}` : `Marked ${v} as not a version of ${o}`,
    undo,
  )
}
