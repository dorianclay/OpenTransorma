// How the responsive tile grid is laid out (grid.tsx draws it): kept apart from the
// component so it can be tested as plain arithmetic.

/** Tiles are never narrower than this, unless keeping them under the maximum needs it. */
export const MIN_TILE = 160
/** Nor wider than this. */
export const MAX_TILE = 250
/** Between columns. */
export const GAP = 20
/** A row's height besides its artwork: the name and subtitle below it, and spacing. */
export const TILE_TEXT = 64

export type GridLayout = { columns: number; tileWidth: number; rowHeight: number }

/**
 * How a grid `width` pixels wide is laid out: the most columns of at least
 * [`MIN_TILE`] that fit, or more if tiles would otherwise be wider than
 * [`MAX_TILE`]; the tiles share the width, so the row fills it.
 */
export function gridLayout(width: number): GridLayout {
  if (!(width > 0)) return { columns: 1, tileWidth: MIN_TILE, rowHeight: MIN_TILE + TILE_TEXT }
  const fit = Math.floor((width + GAP) / (MIN_TILE + GAP))
  const needed = Math.ceil((width + GAP) / (MAX_TILE + GAP))
  const columns = Math.max(1, fit, needed)
  const tileWidth = (width - GAP * (columns - 1)) / columns
  return { columns, tileWidth, rowHeight: Math.ceil(tileWidth) + TILE_TEXT }
}
