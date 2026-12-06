// Opening a Song (rather than playing it), from the search drop-down or the player bar:
// a Song on an Album opens that Album's page with the Song highlighted and scrolled
// into view; a Song on no Album opens its own Song page (docs/spec/browse.md).
import { useCallback } from 'react'
import * as api from '../api'
import type { Route } from '../routes'
import { useRouter } from '../routes'

/** Where opening the Song `id` goes. */
export async function songRoute(id: string): Promise<Route> {
  try {
    const album = (await api.songDetails(id))?.album
    if (album) return { view: 'album', artist: album.albumArtist, title: album.title, song: id }
  } catch {
    // Its page still says what is known about it.
  }
  return { view: 'song', id }
}

/** Opens a Song: its Album with it highlighted, else its Song page. */
export function useOpenSong(): (id: string) => Promise<void> {
  const { navigate } = useRouter()
  return useCallback(async (id: string) => navigate(await songRoute(id)), [navigate])
}
