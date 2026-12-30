// The playing Song's waveform in the seek bar's place (docs/spec/waveform.md): a slider
// drawn as two canvases, full colour up to the playhead and faded after it. They are
// drawn once; moving the playhead only moves where each is clipped.
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { KeyboardEvent, PointerEvent } from 'react'
import type { PlayerStatus } from '../api'
import { formatDuration } from '../format'
import { playbackOf } from '../player'
import type { Player } from '../player'
import { SeekBar } from '../shell/PlayerControls'
import { HEIGHT_PX } from './api'
import type { Look, Wave } from './api'
import { draw, keepDrawn, paletteOf } from './draw'
import { useWaveform, useWaveformSettings } from './store'
import './waveform.css'

const STEP_MS: Record<string, number> = {
  ArrowLeft: -5000,
  ArrowDown: -5000,
  ArrowRight: 5000,
  ArrowUp: 5000,
  PageDown: -30_000,
  PageUp: 30_000,
}

/** End goes this far before the end: right at it, the next Song would start. */
const BEFORE_END_MS = 1000

/** How often the playhead moves between the player's once-a-second statuses. */
const GLIDE_MS = 100

/**
 * The seek bar: the waveform when the user wants it and it is ready, else the plain one.
 * With the option on, the plain one sits in the waveform's height, so nothing jumps.
 */
export function PlayerSeek({ player }: { player: Player }) {
  const { settings } = useWaveformSettings()
  const on = settings?.on ?? false
  const song = player.nowPlaying?.id ?? null
  const ready = useWaveform(song, on)
  const box = useRef<HTMLDivElement>(null)

  // While a slider is held, it isn't swapped for the other under the pointer.
  const [held, setHeld] = useState<{ song: string | null; wave: Wave | null } | null>(null)
  const wave = held?.song === song ? held.wave : ready
  useEffect(() => {
    if (!held) return
    const letGo = () => setHeld(null)
    window.addEventListener('pointerup', letGo)
    window.addEventListener('pointercancel', letGo)
    return () => {
      window.removeEventListener('pointerup', letGo)
      window.removeEventListener('pointercancel', letGo)
    }
  }, [held])

  // The keyboard focus moves over to the slider that takes the other's place.
  const focused = useRef(false)
  const showsWave = wave !== null
  useLayoutEffect(() => {
    if (!focused.current || document.activeElement !== document.body) return
    box.current?.querySelector<HTMLElement>('input, [role="slider"]')?.focus()
  }, [showsWave])

  if (!settings?.on) return <SeekBar player={player} />
  const height = HEIGHT_PX[settings.height]
  return (
    <div
      ref={box}
      className="seek-place"
      onFocus={() => (focused.current = true)}
      onBlur={() => (focused.current = false)}
      onPointerDown={() => setHeld({ song, wave })}
    >
      {wave && song !== null ? (
        <WaveformBar player={player} song={song} wave={wave} look={settings} height={height} />
      ) : (
        <SeekBar player={player} height={height} />
      )}
    </div>
  )
}

/** How long ago `status` was read, moving on while the Song plays. */
function useSince(status: PlayerStatus): number {
  const [now, setNow] = useState({ status, since: 0 })
  const playing = status.state === 'playing'
  useEffect(() => {
    if (!playing) return
    const read = performance.now()
    const timer = setInterval(() => setNow({ status, since: performance.now() - read }), GLIDE_MS)
    return () => clearInterval(timer)
  }, [status, playing])
  return playing && now.status === status ? now.since : 0
}

type BarProps = { player: Player; song: string; wave: Wave; look: Look; height: number }

function WaveformBar({ player, song, wave, look, height }: BarProps) {
  const { duration, position, canSeek } = playbackOf(player)
  const length = duration ?? 0
  const since = useSince(player.status)

  // Where the user is going: while dragging, and until the player has got there. In a ref
  // too, so quick key presses add up before the next render.
  type Target = { song: string; ms: number; dragging: boolean }
  const [target, setTarget] = useState<Target | null>(null)
  const latest = useRef<Target | null>(null)
  const aim = (next: Target | null) => {
    latest.current = next
    setTarget(next)
  }
  // Never into the Song that follows, if this one ends meanwhile.
  const aimed = target?.song === song ? target : null
  const dragging = canSeek && (aimed?.dragging ?? false)
  const shown = Math.min(length, Math.max(0, aimed?.ms ?? position + since))

  const seeks = useRef(0)
  async function seek(ms: number) {
    const mine = ++seeks.current
    aim({ song, ms, dragging: false })
    await player.seek(ms)
    if (mine === seeks.current && !latest.current?.dragging) aim(null)
  }

  const box = useRef<HTMLDivElement>(null)
  const played = useRef<HTMLCanvasElement>(null)
  const rest = useRef<HTMLCanvasElement>(null)
  const { colours, shape, sides } = look
  useEffect(() => {
    const canvases = [played.current!, rest.current!]
    return keepDrawn(box.current!, () => {
      const palette = paletteOf(box.current!, colours)
      const ratio = window.devicePixelRatio || 1
      for (const canvas of canvases) draw(canvas, wave, { colours, shape, sides, height: look.height }, palette, ratio)
    })
  }, [wave, colours, shape, sides, look.height])

  const [pointed, setPointed] = useState<number | null>(null)
  const timeAt = (e: PointerEvent) => {
    const { left, width } = box.current!.getBoundingClientRect()
    return width > 0 ? Math.min(1, Math.max(0, (e.clientX - left) / width)) * length : 0
  }

  function onPointerDown(e: PointerEvent<HTMLDivElement>) {
    if (!canSeek || e.button !== 0) return
    e.currentTarget.setPointerCapture(e.pointerId)
    aim({ song, ms: timeAt(e), dragging: true })
  }
  function onPointerMove(e: PointerEvent) {
    setPointed(timeAt(e))
    if (dragging) aim({ song, ms: timeAt(e), dragging: true })
  }
  function onPointerUp(e: PointerEvent) {
    const from = latest.current
    if (!from?.dragging) return
    if (canSeek && from.song === song) void seek(timeAt(e))
    else aim(null)
  }

  function onKeyDown(e: KeyboardEvent) {
    // With a modifier it is a shortcut for something else.
    if (!canSeek || dragging || e.altKey || e.ctrlKey || e.metaKey) return
    const from = latest.current?.song === song ? latest.current.ms : shown
    let to: number
    if (e.key === 'Home') to = 0
    else if (e.key === 'End') to = length - BEFORE_END_MS
    else if (e.key in STEP_MS) to = from + STEP_MS[e.key]
    else return
    e.preventDefault()
    void seek(Math.min(length, Math.max(0, to)))
  }

  const percent = (ms: number) => `${length > 0 ? (ms / length) * 100 : 0}%`
  const at = percent(shown)
  const label = !canSeek ? null : dragging ? shown : pointed
  return (
    <div className="seek" style={{ height }}>
      <span className="small muted time">{formatDuration(shown)}</span>
      <div
        ref={box}
        className={`waveform${dragging ? ' waveform-dragging' : ''}`}
        role="slider"
        tabIndex={canSeek ? 0 : -1}
        aria-label="Seek"
        aria-disabled={!canSeek}
        aria-valuemin={0}
        aria-valuemax={length}
        aria-valuenow={Math.min(length, Math.round(shown / 1000) * 1000)}
        aria-valuetext={`${formatDuration(shown)} of ${formatDuration(duration)}`}
        onKeyDown={onKeyDown}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={() => latest.current?.dragging && aim(null)}
        onPointerLeave={() => setPointed(null)}
      >
        <canvas ref={rest} className="waveform-rest" style={{ clipPath: `inset(0 0 0 ${at})` }} />
        <canvas ref={played} style={{ clipPath: `inset(0 calc(100% - ${at}) 0 0)` }} />
        {length > 0 && <span className="waveform-playhead" style={{ left: at }} />}
        {label !== null && (
          <>
            {!dragging && <span className="waveform-pointer" style={{ left: percent(label) }} />}
            <span
              className="waveform-time"
              aria-hidden="true"
              // Kept over the waveform at either end.
              style={{ left: `clamp(22px, ${percent(label)}, calc(100% - 22px))` }}
            >
              {formatDuration(label)}
            </span>
          </>
        )}
      </div>
      <span className="small muted time">{formatDuration(duration)}</span>
    </div>
  )
}
