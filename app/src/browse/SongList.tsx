// A Song table on a Browse page: click plays from that Song through the page's
// source. The row menu (shared with Files and Search) opens a Song's page, adds Songs
// to a Playlist or edits their Tags.
import { useState } from 'react'
import type { SongRow } from '../api'
import type { Player } from '../player'
import { AddToPlaylistMenu } from '../playlists/AddToPlaylist'
import { Menu, MenuItem } from '../playlists/Overlays'
import { useRouter } from '../routes'
import { editTags } from '../tags/open'
import { ROW_HEIGHT, SongTable } from '../views/SongTable'

/** The table header's height, so a list sized to its rows shows them all. */
const HEAD_HEIGHT = 38

export type RowMenuAt = { songs: string[]; at: { x: number; y: number } }

/** The menu of one or more Song rows: Show Song (one row), Add to Playlist…. */
export function SongRowMenu({ menu, onClose }: { menu: RowMenuAt; onClose: () => void }) {
  const { navigate } = useRouter()
  const [adding, setAdding] = useState(false)
  if (adding) return <AddToPlaylistMenu songs={menu.songs} at={menu.at} onClose={onClose} />
  return (
    <Menu at={menu.at} label="Songs" onClose={onClose}>
      {menu.songs.length === 1 && (
        <MenuItem
          onSelect={() => {
            onClose()
            navigate({ view: 'song', id: menu.songs[0] })
          }}
        >
          Show Song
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
}: {
  label: string
  count: number
  rowAt: (index: number) => SongRow | undefined
  need?: (start: number, end: number) => void
  player: Player
  onPlay: (index: number) => void
  /** Sized to its rows, up to this many, instead of filling the page. */
  maxRows?: number
}) {
  const [menu, setMenu] = useState<RowMenuAt | null>(null)
  const table = (
    <SongTable
      count={count}
      rowAt={rowAt}
      need={need}
      label={label}
      currentId={player.nowPlaying?.id ?? null}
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
