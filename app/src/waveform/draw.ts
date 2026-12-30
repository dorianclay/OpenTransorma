// Drawing a waveform on a canvas, in the user's colours, shape and sides
// (docs/spec/waveform.md, "The user's choices").
import type { Look, Wave } from './api'

export type Rgb = [number, number, number]

export type Palette = {
  /** Low, mid and high. */
  bands: [Rgb, Rgb, Rgb]
  accent: string
}

/** A part of a column: how high it reaches (0 to 1) and its colour. */
export type Part = { level: number; colour: string }

/** Below this (-60 dB) a Song counts as silent, or its noise would fill the height. */
const SILENCE = 0.001

/** A bar and the space after it, in CSS px. */
const BAR_STEP = 4
const BAR_WIDTH = 2.5

const css = (rgb: number[]) => `rgb(${rgb.map(Math.round).join(', ')})`

/** The average level over some points, by energy: what the ear takes as how loud it is. */
const average = (levels: Float32Array) => Math.sqrt(levels.reduce((sum, v) => sum + v * v, 0) / levels.length)

/**
 * One colour for a point: a mix of the bands' colours. The weights are steep, so the
 * strongest band clearly leads, and the brightness lost in mixing is brought back; a
 * plain average turns most Songs a muddy brown.
 */
export function blend(low: number, mid: number, high: number, bands: Palette['bands']): Rgb {
  // Mid and high are nudged to where they look as strong as they sound.
  const weights = [low ** 4, (mid * 0.95) ** 4, (high * 1.1) ** 4]
  const sum = weights[0] + weights[1] + weights[2]
  if (sum === 0) return bands[0]
  const mean = (of: (band: Rgb) => number) => bands.reduce((n, band, i) => n + of(band) * weights[i], 0) / sum
  const mixed = [0, 1, 2].map((k) => mean((band) => band[k]))
  const lift = mean((band) => Math.max(...band)) / Math.max(...mixed, 1)
  return mixed.map((v) => Math.min(255, Math.round(v * lift))) as Rgb
}

/**
 * What to draw in each of `count` columns, back to front. A column is as high as the Song
 * is loud there, not as its highest sample: in most modern music that is at the maximum
 * nearly all the time, which would draw a solid block. Levels are stretched so that the
 * loudest column fills the height, however quiet the Song is.
 */
export function columns(wave: Wave, count: number, colours: Look['colours'], palette: Palette): Part[][] {
  const { bands, accent } = palette
  const points = wave.low.length
  const loudness = Array.from({ length: count }, (_, i) => {
    const from = Math.floor((i / count) * points)
    const to = Math.max(from + 1, Math.floor(((i + 1) / count) * points))
    return [wave.low, wave.mid, wave.high].map((band) => average(band.subarray(from, to)))
  })
  if (colours === 'layers') {
    const top = Math.max(SILENCE, ...loudness.flat())
    return loudness.map((levels) => levels.map((level, k) => ({ level: level / top, colour: css(bands[k]) })))
  }
  const whole = loudness.map((levels) => Math.hypot(...levels))
  const top = Math.max(SILENCE, ...whole)
  return loudness.map(([low, mid, high], i) => [
    { level: whole[i] / top, colour: colours === 'accent' ? accent : css(blend(low, mid, high, bands)) },
  ])
}

/** Draws the whole waveform, `ratio` device pixels to a CSS px. */
export function draw(canvas: HTMLCanvasElement, wave: Wave, look: Look, palette: Palette, ratio: number) {
  const width = Math.round(canvas.clientWidth * ratio)
  const height = Math.round(canvas.clientHeight * ratio)
  // Setting the size also clears it.
  canvas.width = width
  canvas.height = height
  const c = canvas.getContext('2d')
  if (!c || width === 0) return
  const bars = look.shape === 'bars'
  const mirrored = look.sides === 'mirrored'
  const step = bars ? Math.max(2, Math.round(BAR_STEP * ratio)) : 1
  const wide = bars ? Math.max(1, Math.round(BAR_WIDTH * ratio)) : 1
  // The gap after the last bar needn't fit.
  const count = Math.max(1, Math.floor((width + step - wide) / step))
  // A thin line where it is silent, so the bar never looks empty.
  const least = Math.max(1, Math.round(ratio))
  columns(wave, count, look.colours, palette).forEach((parts, i) => {
    parts.forEach(({ level, colour }, layer) => {
      const tall = Math.min(1, level) * height
      if (layer > 0 && tall < least) return
      const size = Math.max(least, tall)
      const y = mirrored ? (height - size) / 2 : height - size
      c.fillStyle = colour
      // Not in WebKit before Safari 16, which macOS 12 may have.
      if (bars && 'roundRect' in c) {
        const round = wide / 2
        c.beginPath()
        c.roundRect(i * step, y, wide, size, mirrored ? round : [round, round, 0, 0])
        c.fill()
      } else c.fillRect(i * step, y, wide, size)
    })
  })
}

/** The colours the stylesheet gives `element` now, in the theme it is in. */
export function paletteOf(element: Element, colours: Look['colours']): Palette {
  const style = getComputedStyle(element)
  const value = (name: string) => style.getPropertyValue(name).trim()
  const set = colours === 'dj' ? 'dj' : 'warm'
  const band = (name: string): Rgb => {
    const hex = value(`--wave-${set}-${name}`)
    return [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) || 0) as Rgb
  }
  return { bands: [band('low'), band('mid'), band('high')], accent: value('--accent') }
}

/**
 * Calls `redraw` now and whenever the canvases need it: their size, the theme (the
 * computer's or the one pinned in Settings) or the display's scale changed.
 */
export function keepDrawn(box: Element, redraw: () => void): () => void {
  redraw()
  const sizes = new ResizeObserver(redraw)
  sizes.observe(box)
  const dark = matchMedia('(prefers-color-scheme: dark)')
  dark.addEventListener('change', redraw)
  // theme.ts puts the pinned theme on <html>.
  const pinned = new MutationObserver(redraw)
  pinned.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] })
  // The query names the scale there is now, so it is made again after each change.
  let scale: MediaQueryList | null = null
  const watchScale = () => {
    scale?.removeEventListener('change', rescaled)
    const ratio = window.devicePixelRatio || 1
    scale = matchMedia(`(resolution: ${ratio}dppx), (-webkit-device-pixel-ratio: ${ratio})`)
    scale.addEventListener('change', rescaled)
  }
  const rescaled = () => {
    watchScale()
    redraw()
  }
  watchScale()
  return () => {
    sizes.disconnect()
    dark.removeEventListener('change', redraw)
    pinned.disconnect()
    scale?.removeEventListener('change', rescaled)
  }
}
