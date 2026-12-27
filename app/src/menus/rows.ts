// What a Song list opens the Song menu with, from the rows it is for.
import type { SongRow } from '../api'
import type { At } from './items'

/** The row or the selection, in the order shown. */
export type SongMenuAt = {
  songs: string[]
  at: At
  /** The Song's row, when there is one Song and the list has it at hand. */
  row?: SongRow
  /** Play for one Song: what a double-click on it does. Else only the Songs are played. */
  onPlay?: () => void
}

/** The menu for the rows at `indexes`; `play` plays the list from a row. */
export function menuForRows(
  indexes: number[],
  at: At,
  rowAt: (index: number) => SongRow | undefined,
  play: (index: number, song: SongRow) => void,
): SongMenuAt {
  const rows = indexes.flatMap((i) => rowAt(i) ?? [])
  const songs = rows.map((r) => r.id)
  if (indexes.length !== 1 || rows.length !== 1) return { songs, at }
  return { songs, at, row: rows[0], onPlay: () => play(indexes[0], rows[0]) }
}
