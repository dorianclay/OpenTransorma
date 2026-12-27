// A Song table on a Browse page: a click selects, a double-click or Enter plays from
// that Song through the page's source. A row's menu is the Song menu (menus/SongMenu.tsx).
import { useState } from 'react'
import type { SongRow } from '../api'
import { menuForRows } from '../menus/rows'
import type { SongMenuAt } from '../menus/rows'
import { SongMenu } from '../menus/SongMenu'
import type { Player } from '../player'
import { ROW_HEIGHT, SongTable } from '../views/SongTable'

/** The table header's height, so a list sized to its rows shows them all. */
const HEAD_HEIGHT = 38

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
  const [menu, setMenu] = useState<SongMenuAt | null>(null)
  const table = (
    <SongTable
      count={count}
      rowAt={rowAt}
      need={need}
      label={label}
      currentId={player.nowPlaying?.id ?? null}
      reveal={reveal}
      onPlay={(index) => onPlay(index)}
      onRowMenu={(indexes, at) => setMenu(menuForRows(indexes, at, rowAt, onPlay))}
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
      {menu && <SongMenu {...menu} onClose={() => setMenu(null)} />}
    </>
  )
}
