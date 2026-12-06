// The playing Song's artwork at the lower left of the player bar (#158): the artwork
// embedded in its file, else its Album's cover, else a placeholder. Clicking it opens
// the Song (#127), as its title does.
import { useEffect, useState } from 'react'
import * as api from '../api'
import type { SongRow } from '../api'
import { albumView } from '../browse/api'
import { useArtwork, useArtworkRead } from '../browse/artwork'
import { concerns, useSongsChanged } from '../songsChanged'

/**
 * The Song whose artwork stands for the Album of the Song `id`, or null (no Album, or
 * not looked up: `id` null). Looked up again when the Song changes.
 */
function useAlbumCover(id: string | null): string | null {
  const [found, setFound] = useState<{ id: string; cover: string | null } | null>(null)
  const [edits, setEdits] = useState(0)
  useSongsChanged((changed) => id !== null && concerns(changed, id) && setEdits((n) => n + 1))
  useEffect(() => {
    if (id === null) return
    let live = true
    ;(async () => {
      const album = (await api.songDetails(id))?.album
      const view = album ? await albumView(album.albumArtist, album.title) : null
      if (live) setFound({ id, cover: view?.cover ?? null })
    })().catch(() => live && setFound({ id, cover: null }))
    return () => {
      live = false
    }
  }, [id, edits])
  return id !== null && found?.id === id ? found.cover : null
}

/** The artwork to show for a Song: its own, else its Album's; null for none (yet). */
function usePlayingArtwork(song: SongRow): string | null {
  const own = useArtworkRead(song.id)
  // Only once the Song's own file turns out to have none.
  const albumCover = useAlbumCover(own === null ? song.id : null)
  const album = useArtwork(albumCover !== null && albumCover !== song.id ? albumCover : null)
  return own ?? album
}

export function PlayerArtwork({ song, onOpen }: { song: SongRow; onOpen: () => void }) {
  const url = usePlayingArtwork(song)
  // Not focusable: the title beside it opens the same Song from the keyboard.
  return (
    <button type="button" className="player-art" tabIndex={-1} aria-hidden="true" onClick={onOpen}>
      {url ? <img src={url} alt="" /> : <span className="player-art-none" />}
    </button>
  )
}
