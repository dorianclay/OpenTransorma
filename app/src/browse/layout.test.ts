// The grid's layout math, and the CSS the layout fixes of issue #90 rely on. jsdom
// does no layout, so the stylesheets are checked as text (read from disk: Vitest
// hands CSS imports over empty).
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { GAP, MAX_TILE, MIN_TILE, TILE_TEXT, gridLayout } from './layout'

// Line endings normalized: a Windows checkout has CRLF.
const css = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8').replace(/\r\n/g, '\n')
const indexCss = css('../index.css')
const browseCss = css('./browse.css')

/** The declarations of the rule whose selector list is exactly `selector`. */
function rule(sheet: string, selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const found = new RegExp(`(?:^|\\n)${escaped}\\s*\\{([^}]*)\\}`).exec(sheet)
  if (!found) throw new Error(`no rule for ${selector}`)
  return found[1]
}

describe('gridLayout', () => {
  it('fills the width exactly: columns and gaps add up to it', () => {
    for (let width = 120; width <= 4000; width += 7) {
      const { columns, tileWidth } = gridLayout(width)
      expect(columns * tileWidth + (columns - 1) * GAP).toBeCloseTo(width, 6)
    }
  })

  it('adds a column as soon as one more minimum-size tile fits', () => {
    expect(gridLayout(MIN_TILE * 5 + GAP * 4).columns).toBe(5)
    expect(gridLayout(MIN_TILE * 5 + GAP * 4 - 1).columns).toBe(4)
    expect(gridLayout(1000)).toEqual({ columns: 5, tileWidth: 184, rowHeight: 184 + TILE_TEXT })
  })

  it('keeps tiles between the minimum and maximum size at any normal width', () => {
    for (let width = 2 * MIN_TILE + GAP; width <= 4000; width += 3) {
      const { tileWidth } = gridLayout(width)
      expect(tileWidth).toBeGreaterThanOrEqual(MIN_TILE)
      expect(tileWidth).toBeLessThanOrEqual(MAX_TILE)
    }
  })

  it('never makes a tile wider than the maximum, even when the view is narrow', () => {
    for (let width = 1; width < 2 * MIN_TILE + GAP; width++) expect(gridLayout(width).tileWidth).toBeLessThanOrEqual(MAX_TILE)
    expect(gridLayout(150)).toMatchObject({ columns: 1, tileWidth: 150 })
  })

  it('makes rows as tall as their tiles plus the text under them', () => {
    expect(gridLayout(1333).rowHeight).toBe(Math.ceil(gridLayout(1333).tileWidth) + TILE_TEXT)
  })

  it('has a usable answer before the view is measured', () => {
    expect(gridLayout(0)).toEqual({ columns: 1, tileWidth: MIN_TILE, rowHeight: MIN_TILE + TILE_TEXT })
  })
})

describe('layout CSS', () => {
  it('gives the shell one shrinkable column, so no page can widen the window', () => {
    const index = indexCss
    expect(rule(index, '.shell')).toMatch(/grid-template-columns:\s*minmax\(0,\s*1fr\)/)
    expect(rule(index, '.middle')).toMatch(/min-width:\s*0/)
    expect(rule(index, '.main')).toMatch(/min-width:\s*0/)
  })

  it('scrolls a shelf inside itself', () => {
    expect(rule(browseCss, '.shelf-row')).toMatch(/overflow-x:\s*auto/)
  })

  it('sizes grid tiles by their column, square artwork included', () => {
    const browse = browseCss
    expect(rule(browse, '.tile-grid-row .tile')).toMatch(/width:\s*auto/)
    expect(rule(browse, '.tile-grid-row .tile-art,\n.tile-grid-row .tile-loading')).toMatch(/aspect-ratio:\s*1/)
  })
})
