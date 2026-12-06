// A Song table on a Browse page: a click selects, a double-click or Enter plays from
// that Song through the page's source. The row menu (shared with Files and Search) queues Songs, opens a Song's
// page, adds Songs to a Playlist or edits their Tags.
import { useState } from 'react'
import type { SongRow } from '../api'
import type { Player } from '../player'
import { addToCrate } from '../crate/addToCrate'
import { AddToPlaylistMenu } from '../playlists/AddToPlaylist'
import { Menu, MenuItem } from '../playlists/Overlays'
import { useRouter } from '../routes'
import { useLookUp } from '../lookup/lookUp'
import { editTags } from '../tags/open'
import { ROW_HEIGHT, SongTable } from '../views/SongTable'
import { queueSongs } from './util'

/** The table header's height, so a list sized to its rows shows them all. */
const HEAD_HEIGHT = 38

export type RowMenuAt = { songs: string[]; at: { x: number; y: number } }

/**
 * Play next and Add to end of Queue for one row or the selection, in the order the
 * list shows them. Every Song list's row menu starts with these.
 */
export function QueueMenuItems({ songs, onClose }: { songs: string[]; onClose: () => void }) {
  return (
    <>
      <MenuItem
        onSelect={() => {
          onClose()
          void queueSongs(songs, 'next')
        }}
      >
        Play next
      </MenuItem>
      <MenuItem
        onSelect={() => {
          onClose()
          void queueSongs(songs, 'end')
        }}
      >
        Add to end of Queue
      </MenuItem>
    </>
  )
}

/**
 * The menu of one or more Song rows: Play next, Add to end of Queue, Show song details
 * (one row), Add to Playlist…, Edit tags…, Look up online…, Add to Housekeeping Crate….
 */
export function SongRowMenu({ menu, onClose }: { menu: RowMenuAt; onClose: () => void }) {
  const { navigate } = useRouter()
  const [adding, setAdding] = useState(false)
  const lookUp = useLookUp()
  if (adding) return <AddToPlaylistMenu songs={menu.songs} at={menu.at} onClose={onClose} />
  return (
    <Menu at={menu.at} label="Songs" onClose={onClose}>
      <QueueMenuItems songs={menu.songs} onClose={onClose} />
      {menu.songs.length === 1 && (
        <MenuItem
          onSelect={() => {
            onClose()
            navigate({ view: 'song', id: menu.songs[0] })
          }}
        >
          Show song details
        </MenuItem>
      )}
      <MenuItem onSelect={() => setAdding(true)}>Add to Playlist…</MenuItem>
      <MenuItem
        onSelect={() => {
          onClose()
          editTags(menu.songs)
        }}
      >
        Edit tags…
      </MenuItem>
      <MenuItem
        onSelect={() => {
          onClose()
          lookUp(menu.songs)
        }}
      >
        Look up online…
      </MenuItem>
      <MenuItem
        onSelect={() => {
          onClose()
          addToCrate(menu.songs)
        }}
      >
        Add to Housekeeping Crate…
      </MenuItem>
    </Menu>
  )
}

export function SongList({
  label,
  count,
  rowAt,
  need,
  player,
  onPlay,
  maxRows,
  reveal,
}: {
  label: string
  count: number
  rowAt: (index: number) => SongRow | undefined
  need?: (start: number, end: number) => void
  player: Player
  onPlay: (index: number) => void
  /** Sized to its rows, up to this many, instead of filling the page. */
  maxRows?: number
  /** A Song to highlight and scroll into view (an Album opened from search or the player bar). */
  reveal?: string
}) {
  const [menu, setMenu] = useState<RowMenuAt | null>(null)
  const table = (
    <SongTable
      count={count}
      rowAt={rowAt}
      need={need}
      label={label}
      currentId={player.nowPlaying?.id ?? null}
      reveal={reveal}
      onPlay={(index) => onPlay(index)}
      onRowMenu={(indexes, at) => setMenu({ songs: indexes.flatMap((i) => rowAt(i)?.id ?? []), at })}
    />
  )
  return (
    <>
      {maxRows ? (
        <div className="song-list-sized" style={{ height: HEAD_HEIGHT + Math.min(count, maxRows) * ROW_HEIGHT + 2 }}>
          {table}
        </div>
      ) : (
        table
      )}
      {menu && <SongRowMenu menu={menu} onClose={() => setMenu(null)} />}
    </>
  )
}
