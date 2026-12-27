// The menu of an Album, Artist, Genre or Style, the same wherever it is shown: a tile, a
// chip, a jump-link, a page's header or a search result. Its Songs are only looked up
// once something is chosen, since an Artist or Genre can have thousands.
import { useState } from 'react'
import * as browse from '../browse/api'
import type { PlaySource } from '../browse/api'
import { playFrom, queuePage } from '../browse/util'
import { useLookUp } from '../lookup/lookUp'
import { AddToPlaylistMenu } from '../playlists/AddToPlaylist'
import { Menu, MenuItem } from '../playlists/Overlays'
import { openDialog, showToast, useReadOnly } from '../playlists/store'
import { useRouter } from '../routes'
import { editAlbum } from '../tags/open'
import { InfoDialog } from './InfoDialog'
import type { At, Entity } from './items'

export function EntityMenu({ entity, at, onClose }: { entity: Entity; at: At; onClose: () => void }) {
  const { navigate } = useRouter()
  const readOnly = useReadOnly()
  const lookUp = useLookUp()
  const [adding, setAdding] = useState<string[] | null>(null)
  if (adding) return <AddToPlaylistMenu songs={adding} at={at} onClose={onClose} />

  const what = entity.kind === 'album' ? entity.title : entity.name

  /** Runs `action` with what the entity plays, or says it is gone. */
  async function withSource(action: (source: PlaySource) => unknown) {
    try {
      const source = await browse.resolve(entity)
      if (source) return await action(source)
      showToast(`${what} has no songs in your library any more`)
    } catch (e) {
      showToast(`Couldn't find the songs of ${what}: ${e}`)
    }
    onClose()
  }
  const withSongs = (action: (songs: string[]) => void) =>
    withSource(async (source) => action(await browse.songIds(source)))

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
    <Menu at={at} label={what} onClose={onClose}>
      {item('Play', () => void withSource((s) => playFrom(s, what, 0, false)))}
      {item('Shuffle play', () => void withSource((s) => playFrom(s, what, 0, true)))}
      {item('Play next', () => void withSource((s) => queuePage(s, what, 'next')))}
      {item('Add to queue', () => void withSource((s) => queuePage(s, what)))}
      {/* Stays open until the Songs are known, then becomes the list of Playlists. */}
      <MenuItem disabled={readOnly} onSelect={() => void withSongs(setAdding)}>
        Add to playlist…
      </MenuItem>
      {item('Info', () => openDialog((close) => <InfoDialog entity={entity} close={close} />))}
      {entity.kind === 'album' && (
        <>
          {item('Go to artist', () => navigate({ view: 'artist', name: entity.artist }))}
          {item('Edit album…', () => void withSongs(editAlbum), readOnly)}
          {item('Look up online…', () => void withSongs(lookUp), readOnly)}
        </>
      )}
    </Menu>
  )
}
