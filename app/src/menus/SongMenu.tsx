// The Song menu: the one every Song has, wherever it is shown. A Song list opens it for
// a row or the selection; the Queue adds Remove from queue, a Playlist Remove from
// playlist; and the playing Song has it without Play and Play next.
import { useEffect, useState } from 'react'
import * as api from '../api'
import type { SongRow } from '../api'
import { queueSongs } from '../browse/util'
import { addToCrate } from '../crate/addToCrate'
import { useLookUp } from '../lookup/lookUp'
import { songName } from '../player'
import { AddToPlaylistMenu } from '../playlists/AddToPlaylist'
import { Menu, MenuItem } from '../playlists/Overlays'
import { showToast, useReadOnly } from '../playlists/store'
import { useRouter } from '../routes'
import { editTags } from '../tags/open'
import { fileManager } from './fileManager'
import type { SongMenuAt } from './rows'

/** Plays just these Songs, in the order given. */
async function playSongs(songs: string[]) {
  try {
    await api.queuePlay(songs, 0, { kind: 'songs' })
  } catch (e) {
    showToast(`Couldn't play ${songs.length === 1 ? 'that song' : 'those songs'}: ${e}`)
  }
}

/**
 * The row of the menu's one Song: null when it isn't in the Library any more, undefined
 * for several Songs or while it is read.
 */
function useRow(songs: string[], given: SongRow | null | undefined): SongRow | null | undefined {
  const [read, setRead] = useState<{ id: string; row: SongRow | null } | null>(null)
  const id = songs.length === 1 && given === undefined ? songs[0] : null
  useEffect(() => {
    if (id === null) return
    let live = true
    api.songsById([id]).then(
      (rows) => live && rows && setRead({ id, row: rows[0] ?? null }),
      () => {},
    )
    return () => {
      live = false
    }
  }, [id])
  if (id === null) return given
  return read?.id === id ? read.row : undefined
}

export function SongMenu({
  songs,
  at,
  row: given,
  onPlay,
  playing = false,
  playDisabled = false,
  remove,
  onClose,
}: Omit<SongMenuAt, 'row'> & {
  /** Null: known not to be in the Library any more. */
  row?: SongRow | null
  /** The playing Song's menu: no Play and Play next. */
  playing?: boolean
  playDisabled?: boolean
  /** The last item, taking the Songs out of the list they are in. */
  remove?: { label: string; disabled?: boolean; onSelect: () => void }
  onClose: () => void
}) {
  const { navigate } = useRouter()
  const readOnly = useReadOnly()
  const lookUp = useLookUp()
  const [adding, setAdding] = useState(false)
  const row = useRow(songs, given)
  if (adding) return <AddToPlaylistMenu songs={songs} at={at} onClose={onClose} />

  const one = songs.length === 1 ? songs[0] : null
  const gone = row === null
  const missing = row?.status === 'missing'
  const manager = fileManager()

  /** Album and Artist as their pages are named: the row only has the Tags as written. */
  async function goTo(what: 'album' | 'artist') {
    try {
      const details = await api.songDetails(one!)
      const artist = details?.artists[0]
      if (what === 'album' && details?.album) {
        navigate({ view: 'album', artist: details.album.albumArtist, title: details.album.title, song: one! })
      } else if (what === 'artist' && artist) navigate({ view: 'artist', name: artist })
      else showToast(what === 'album' ? 'This song is on no album' : 'This song has no artist')
    } catch (e) {
      showToast(`Couldn't open its ${what}: ${e}`)
    }
  }

  async function showInFileManager() {
    try {
      await api.revealSong(one!)
    } catch (e) {
      showToast(`Couldn't show ${row ? `“${songName(row)}”` : 'that song'} in ${manager}: ${e}`)
    }
  }

  const item = (label: string, action: () => void, disabled = false) => (
    <MenuItem
      disabled={disabled}
      onSelect={() => {
        onClose()
        action()
      }}
    >
      {label}
    </MenuItem>
  )

  return (
    <Menu at={at} label="Songs" onClose={onClose}>
      {!playing && item('Play', onPlay ?? (() => void playSongs(songs)), gone || missing || playDisabled)}
      {!playing && item('Play next', () => void queueSongs(songs, 'next'), gone)}
      {item('Add to queue', () => void queueSongs(songs, 'end'), gone)}
      <MenuItem disabled={gone || readOnly} onSelect={() => setAdding(true)}>
        Add to playlist…
      </MenuItem>
      {one !== null && (
        <>
          {item('Go to album', () => void goTo('album'), gone || (row !== undefined && !row.album))}
          {item('Go to artist', () => void goTo('artist'), gone || (row !== undefined && !row.artist))}
          {item('Show song details', () => navigate({ view: 'song', id: one }), gone)}
          {item('Show in Files', () => navigate({ view: 'files', song: one }), gone)}
          {item(`Show in ${manager}`, () => void showInFileManager(), gone || missing)}
        </>
      )}
      {item('Edit tags…', () => editTags(songs), gone || readOnly)}
      {item('Look up online…', () => lookUp(songs), gone || readOnly)}
      {item('Add to housekeeping crate…', () => addToCrate(songs), gone || readOnly)}
      {remove && item(remove.label, remove.onSelect, remove.disabled)}
    </Menu>
  )
}
