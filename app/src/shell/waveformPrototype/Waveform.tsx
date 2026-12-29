// PROTOTYPE (#180): the waveform as a slider. Two canvases, the played look over the
// unplayed one, clipped at the playhead.
import { useEffect, useRef, useState } from 'react'
import type { KeyboardEvent, PointerEvent } from 'react'
import { formatDuration } from '../../format'
import type { Player } from '../../player'
import { useThemeChoice } from '../../theme'
import { waveOf } from './songs'
import type { Wave } from './songs'
import { HEIGHT, useProto } from './store'
import type { Look } from './store'

type Rgb = [number, number, number]
const hex = (h: string): Rgb => [1, 3, 5].map((i) => parseInt(h.trim().slice(i, i + 2), 16)) as Rgb

function draw(canvas: HTMLCanvasElement, wave: Wave, look: Look) {
  const ratio = devicePixelRatio || 1
  const w = (canvas.width = Math.round(canvas.clientWidth * ratio))
  const h = (canvas.height = Math.round(canvas.clientHeight * ratio))
  const c = canvas.getContext('2d')!
  const css = getComputedStyle(canvas)
  const colour = (name: string) => css.getPropertyValue(name)
  const set = look.colours === 'dj' ? 'dj' : 'warm'
  const bands = [hex(colour(`--wf-${set}-low`)), hex(colour(`--wf-${set}-mid`)), hex(colour(`--wf-${set}-high`))]
  const step = look.shape === 'bars' ? Math.round(4 * ratio) : 1
  const width = look.shape === 'bars' ? Math.round(2.5 * ratio) : 1
  const points = wave.peak.length
  // Stretched so the Song's loudest point fills the height, however quiet it is.
  const gain = 1 / wave.peak.reduce((most, v) => Math.max(most, v), 0.01)
  const column = (level: number, x: number, fill: string) => {
    const tall = Math.max(ratio, Math.min(1, level * gain) * h)
    c.fillStyle = fill
    const y = look.sides === 'mirrored' ? (h - tall) / 2 : h - tall
    if (look.shape === 'bars') {
      c.beginPath()
      c.roundRect(x, y, width, tall, look.sides === 'mirrored' ? width / 2 : [width / 2, width / 2, 0, 0])
      c.fill()
    } else c.fillRect(x, y, width, tall)
  }
  for (let x = 0; x + width <= w; x += step) {
    const from = Math.floor((x / w) * points)
    const to = Math.max(from + 1, Math.floor(((x + step) / w) * points))
    const top = (of: Float32Array) => {
      let most = 0
      for (let i = from; i < to && i < points; i++) most = Math.max(most, of[i])
      return most
    }
    const [low, mid, high, peak] = [top(wave.low), top(wave.mid), top(wave.high), top(wave.peak)]
    if (look.colours === 'accent') column(peak, x, colour('--accent'))
    else if (look.colours === 'bands') {
      column(peak, x, `rgb(${bands[0]})`)
      column(Math.min(peak, mid * 0.72), x, `rgb(${bands[1]})`)
      column(Math.min(peak, high * 0.42), x, `rgb(${bands[2]})`)
    } else {
      // Steep weights, and brightness brought back after mixing, so blends don't turn muddy.
      const weights = [low ** 4, (mid * 0.95) ** 4, (high * 1.1) ** 4]
      const sum = weights[0] + weights[1] + weights[2] || 1
      const flat = [0, 1, 2].map((k) => bands.reduce((n, b, i) => n + b[k] * weights[i], 0) / sum)
      const bright = bands.reduce((n, b, i) => n + Math.max(...b) * weights[i], 0) / sum
      const mixed = flat.map((v) => Math.round((v * bright) / Math.max(...flat, 1)))
      column(peak, x, `rgb(${mixed})`)
    }
  }
}

/** The position between the once-a-second statuses, so the playhead glides. */
function useSmooth(position: number, playing: boolean, duration: number) {
  const [now, setNow] = useState(position)
  useEffect(() => {
    const start = performance.now()
    setNow(position)
    if (!playing) return
    const timer = setInterval(() => setNow(Math.min(duration, position + performance.now() - start)), 60)
    return () => clearInterval(timer)
  }, [position, playing, duration])
  return now
}

export function useSeek(player: Player) {
  const { status, queue, nowPlaying } = player
  const duration = status.durationMs ?? nowPlaying?.durationMs ?? 0
  const position = useSmooth(status.positionMs, queue.status === 'playing', duration)
  const [scrub, setScrub] = useState<number | null>(null)
  return { duration, shown: scrub ?? position, scrub, setScrub }
}
export type Seek = ReturnType<typeof useSeek>

export function Waveform({ player, seek }: { player: Player; seek: Seek }) {
  const { look } = useProto()
  const theme = useThemeChoice()
  const { duration, shown, scrub, setScrub } = seek
  const box = useRef<HTMLDivElement>(null)
  const rest = useRef<HTMLCanvasElement>(null)
  const played = useRef<HTMLCanvasElement>(null)
  const [hover, setHover] = useState<number | null>(null)
  const wave = waveOf(player.nowPlaying?.id)

  useEffect(() => {
    if (!wave) return
    const paint = () => {
      draw(rest.current!, wave, look)
      draw(played.current!, wave, look)
    }
    // After the theme is on the page.
    const frame = requestAnimationFrame(paint)
    const sizes = new ResizeObserver(paint)
    sizes.observe(box.current!)
    const dark = matchMedia('(prefers-color-scheme: dark)')
    dark.addEventListener('change', paint)
    return () => {
      cancelAnimationFrame(frame)
      sizes.disconnect()
      dark.removeEventListener('change', paint)
    }
  }, [wave, look, theme])

  // Where the last key press went, so quick presses add up before the player answers.
  const keyed = useRef<{ to: number; at: number } | null>(null)
  const timeAt = (e: PointerEvent) => {
    const r = box.current!.getBoundingClientRect()
    return Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)) * duration
  }
  const onKeyDown = (e: KeyboardEvent) => {
    const jump: Record<string, number> = { ArrowLeft: -5000, ArrowDown: -5000, ArrowRight: 5000, ArrowUp: 5000, PageDown: -30_000, PageUp: 30_000 }
    const recent = keyed.current && performance.now() - keyed.current.at < 400 ? keyed.current.to : shown
    const to = e.key === 'Home' ? 0 : e.key === 'End' ? duration - 1000 : e.key in jump ? recent + jump[e.key] : null
    if (to === null) return
    e.preventDefault()
    const target = Math.min(duration, Math.max(0, to))
    keyed.current = { to: target, at: performance.now() }
    void player.seek(target)
  }
  const percent = (ms: number) => `${duration ? (ms / duration) * 100 : 0}%`
  const pointed = scrub ?? hover
  return (
    <div
      ref={box}
      className={`wf ${scrub !== null ? 'wf-dragging' : ''}`}
      style={{ height: HEIGHT[look.height] }}
      role="slider"
      tabIndex={0}
      aria-label="Seek"
      aria-valuemin={0}
      aria-valuemax={duration}
      aria-valuenow={Math.round(shown)}
      aria-valuetext={`${formatDuration(shown)} of ${formatDuration(duration)}`}
      onKeyDown={onKeyDown}
      onPointerDown={(e) => {
        if (e.button !== 0) return
        e.currentTarget.setPointerCapture(e.pointerId)
        setScrub(timeAt(e))
      }}
      onPointerMove={(e) => (scrub !== null ? setScrub(timeAt(e)) : setHover(timeAt(e)))}
      onPointerUp={(e) => {
        if (scrub === null) return
        void player.seek(timeAt(e)).finally(() => setScrub(null))
      }}
      onPointerCancel={() => setScrub(null)}
      onPointerLeave={() => setHover(null)}
    >
      <canvas ref={rest} className="wf-rest" style={{ clipPath: `inset(0 0 0 ${percent(shown)})` }} />
      <canvas ref={played} className="wf-played" style={{ clipPath: `inset(0 calc(100% - ${percent(shown)}) 0 0)` }} />
      <span className="wf-head" style={{ left: percent(shown) }} />
      {pointed !== null && (
        <>
          {scrub === null && <span className="wf-hover" style={{ left: percent(pointed) }} />}
          <span className="wf-time" style={{ left: `clamp(22px, ${percent(pointed)}, calc(100% - 22px))` }}>{formatDuration(pointed)}</span>
        </>
      )}
    </div>
  )
}
