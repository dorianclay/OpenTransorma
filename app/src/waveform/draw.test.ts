import { afterEach, describe, expect, it, vi } from 'vitest'
import { decodeWave } from './api'
import type { Look, Wave } from './api'
import { blend, columns, draw, keepDrawn } from './draw'
import type { Palette } from './draw'

const palette: Palette = {
  bands: [
    [200, 0, 0],
    [0, 150, 0],
    [0, 0, 100],
  ],
  accent: '#c0613a',
}
const RED = 'rgb(200, 0, 0)'
const GREEN = 'rgb(0, 150, 0)'
const BLUE = 'rgb(0, 0, 100)'

/** A wave from [peak, low, mid, high] at each point. */
const waveOf = (...points: number[][]): Wave => {
  const level = (k: number) => Float32Array.from(points, (p) => p[k])
  return { peak: level(0), low: level(1), mid: level(2), high: level(3) }
}

describe('decodeWave', () => {
  it('reads peak, low, mid and high, and undoes the square root', () => {
    const wave = decodeWave(new Uint8Array([255, 128, 0, 51, 0, 0, 255, 0]).buffer)!
    expect(wave.peak).toEqual(new Float32Array([1, 0]))
    expect(wave.low[0]).toBeCloseTo((128 / 255) ** 2)
    expect(wave.mid).toEqual(new Float32Array([0, 1]))
    expect(wave.high[0]).toBeCloseTo(0.04)
  })

  it('takes nothing as no waveform', () => {
    expect(decodeWave(new ArrayBuffer(0))).toBeNull()
  })
})

describe('blend', () => {
  it('is the colour of a band alone', () => {
    expect(blend(0.3, 0, 0, palette.bands)).toEqual([200, 0, 0])
    expect(blend(0, 0.3, 0, palette.bands)).toEqual([0, 150, 0])
    expect(blend(0, 0, 0.3, palette.bands)).toEqual([0, 0, 100])
  })

  it('lets the strongest band clearly lead', () => {
    const [r, g] = blend(0.6, 0.3, 0, palette.bands)
    expect(g).toBeLessThan(r / 10)
  })

  it('brings a mix back to full brightness', () => {
    // As strong as each other: a plain average would be [100, 75, 0].
    const [r, g] = blend(0.95, 1, 0, palette.bands)
    expect(r).toBeCloseTo(175, -1)
    expect(g).toBeGreaterThan(120)
  })

  it('has a colour for silence', () => {
    expect(blend(0, 0, 0, palette.bands)).toEqual([200, 0, 0])
  })
})

describe('columns', () => {
  it('stretches a quiet Song to the full height', () => {
    const drawn = columns(waveOf([0.5, 0.02, 0, 0], [0.5, 0.01, 0, 0]), 2, 'accent', palette)
    expect(drawn[0][0].level).toBe(1)
    expect(drawn[1][0].level).toBeCloseTo(0.5)
    expect(drawn[0][0].colour).toBe('#c0613a')
  })

  it("doesn't stretch the noise of a silent one", () => {
    const [[part]] = columns(waveOf([0, 0.0001, 0, 0]), 1, 'warm', palette)
    expect(part.level).toBeCloseTo(0.1)
    expect(columns(waveOf([0, 0, 0, 0]), 1, 'warm', palette)[0][0].level).toBe(0)
  })

  it('draws three layers, each at its own height, high in front', () => {
    const [parts] = columns(waveOf([1, 0.5, 0.25, 0.1]), 1, 'layers', palette)
    expect(parts.map((p) => p.colour)).toEqual([RED, GREEN, BLUE])
    expect(parts[0].level).toBeCloseTo(1)
    expect(parts[1].level).toBeCloseTo(0.5)
    expect(parts[2].level).toBeCloseTo(0.2)
  })

  it('shows how loud a Song is even when its peaks are at the maximum throughout', () => {
    const quiet = [1, 0.03, 0.1, 0.06]
    const loud = [1, 0.5, 0.2, 0.1]
    const [[intro], [drop]] = columns(waveOf(quiet, loud), 2, 'warm', palette)
    expect(drop.level).toBe(1)
    expect(intro.level).toBeCloseTo(0.22, 2)
  })

  it('counts every band in how loud it is', () => {
    const [[both], [one]] = columns(waveOf([1, 0.3, 0.4, 0], [1, 0.3, 0, 0]), 2, 'accent', palette)
    expect(both.level).toBe(1)
    expect(one.level).toBeCloseTo(0.6)
  })

  it('averages the points a column covers by energy, and repeats points when there are few', () => {
    const wave = waveOf([1, 1, 0, 0], [1, 1, 0, 0], [1, 0.7, 0, 0], [1, 0.1, 0, 0])
    const levels = (count: number) => columns(wave, count, 'accent', palette).map(([p]) => p.level)
    expect(levels(2).map((v) => v.toFixed(1))).toEqual(['1.0', '0.5'])
    expect(levels(8).map((v) => v.toFixed(1))).toEqual(['1.0', '1.0', '1.0', '1.0', '0.7', '0.7', '0.1', '0.1'])
  })
})

describe('draw', () => {
  const look: Look = { colours: 'warm', shape: 'filled', sides: 'one', height: 'medium' }

  /** A canvas of 100 × 20 CSS px that records the rectangles drawn on it. */
  function canvas(withRoundRect = true) {
    const rects: number[][] = []
    const context: Record<string, unknown> = {
      fillRect: (...r: number[]) => rects.push(r),
      beginPath: () => {},
      fill: () => {},
    }
    if (withRoundRect) context.roundRect = (...r: number[]) => rects.push(r)
    const element = document.createElement('canvas')
    Object.defineProperties(element, { clientWidth: { value: 100 }, clientHeight: { value: 20 } })
    element.getContext = (() => context) as never
    return { element, rects }
  }
  const half = waveOf([1, 1, 0, 0], [1, 0.5, 0, 0])

  it('is sharp at any display scale', () => {
    const { element, rects } = canvas()
    draw(element, half, look, palette, 2)
    expect([element.width, element.height]).toEqual([200, 40])
    expect(rects).toHaveLength(200)
    expect(rects[0]).toEqual([0, 0, 1, 40])
    expect(rects[199]).toEqual([199, 20, 1, 20])
  })

  it('draws bars, one-sided or mirrored', () => {
    const { element, rects } = canvas()
    draw(element, half, { ...look, shape: 'bars' }, palette, 2)
    expect(rects).toHaveLength(25)
    expect(rects[0].slice(0, 4)).toEqual([0, 0, 5, 40])
    expect(rects[24].slice(0, 4)).toEqual([192, 20, 5, 20])

    const mirrored = canvas()
    draw(mirrored.element, half, { ...look, shape: 'bars', sides: 'mirrored' }, palette, 2)
    expect(mirrored.rects[24].slice(0, 4)).toEqual([192, 10, 5, 20])
  })

  it('draws square bars where the browser has no round ones', () => {
    const { element, rects } = canvas(false)
    draw(element, half, { ...look, shape: 'bars' }, palette, 1)
    expect(rects).toHaveLength(25)
  })

  it('draws a thin line for silence', () => {
    const { element, rects } = canvas()
    draw(element, waveOf([0, 0, 0, 0]), look, palette, 2)
    expect(rects[0]).toEqual([0, 38, 1, 2])
  })
})

describe('keepDrawn', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
    delete document.documentElement.dataset.theme
  })

  it('redraws for a new size, theme or display scale, until stopped', async () => {
    let resize = () => {}
    const disconnect = vi.fn()
    vi.stubGlobal(
      'ResizeObserver',
      class {
        constructor(changed: () => void) {
          resize = changed
        }
        observe() {}
        disconnect = disconnect
      },
    )
    const queries = new Map<string, EventTarget>()
    vi.stubGlobal('matchMedia', (query: string) => {
      const target = queries.get(query) ?? new EventTarget()
      queries.set(query, target)
      return target
    })
    const change = (part: string) => {
      const [, target] = [...queries].find(([query]) => query.includes(part))!
      target.dispatchEvent(new Event('change'))
    }
    const redraw = vi.fn()
    vi.stubGlobal('devicePixelRatio', 1)
    const stop = keepDrawn(document.body, redraw)
    expect(redraw).toHaveBeenCalledTimes(1)
    resize()
    expect(redraw).toHaveBeenCalledTimes(2)
    // The computer's theme.
    change('prefers-color-scheme')
    expect(redraw).toHaveBeenCalledTimes(3)
    // The one pinned in Settings.
    document.documentElement.dataset.theme = 'dark'
    await vi.waitFor(() => expect(redraw).toHaveBeenCalledTimes(4))
    // To another display and back.
    vi.stubGlobal('devicePixelRatio', 2)
    change('(resolution: 1dppx)')
    expect(redraw).toHaveBeenCalledTimes(5)
    vi.stubGlobal('devicePixelRatio', 1)
    change('(resolution: 2dppx)')
    expect(redraw).toHaveBeenCalledTimes(6)

    stop()
    change('prefers-color-scheme')
    change('(resolution: 1dppx)')
    document.documentElement.dataset.theme = 'light'
    await Promise.resolve()
    expect(redraw).toHaveBeenCalledTimes(6)
    expect(disconnect).toHaveBeenCalled()
  })
})
