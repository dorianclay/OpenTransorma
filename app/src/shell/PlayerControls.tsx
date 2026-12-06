// The player bar's controls beyond play/pause and previous/next: shuffle, repeat,
// the seek bar and volume.
import { useRef, useState } from 'react'
import type { CSSProperties } from 'react'
import type { Repeat } from '../api'
import { formatDuration } from '../format'
import type { Player } from '../player'
import { Icon } from './Icon'

const REPEAT_LABEL: Record<Repeat, string> = { off: 'Off', all: 'All', one: 'One' }
const NEXT_REPEAT: Record<Repeat, Repeat> = { off: 'all', all: 'one', one: 'off' }

/**
 * How much of a slider's track is filled, as the `--fill` its stylesheet draws: the
 * sliders have no thumb (#158), so the filled part is what shows where they are.
 */
function fillStyle(value: number, max: number): CSSProperties {
  const percent = max > 0 ? Math.min(100, Math.max(0, (value / max) * 100)) : 0
  return { '--fill': `${percent}%` } as CSSProperties
}

export function ShuffleButton({ player }: { player: Player }) {
  const on = player.queue.shuffle
  return (
    <button
      type="button"
      className="icon-button toggle"
      aria-label="Shuffle"
      aria-pressed={on}
      title={on ? 'Shuffle is on' : 'Shuffle is off'}
      onClick={() => player.setShuffle(!on)}
    >
      <Icon name="shuffle" />
    </button>
  )
}

/** Cycles off → repeat the whole Queue → repeat one Song. */
export function RepeatButton({ player }: { player: Player }) {
  const repeat = player.queue.repeat
  const label = `Repeat: ${REPEAT_LABEL[repeat]}`
  return (
    <button
      type="button"
      className="icon-button toggle"
      aria-label={label}
      aria-pressed={repeat !== 'off'}
      title={`${label} (click to change)`}
      onClick={() => player.setRepeat(NEXT_REPEAT[repeat])}
    >
      <Icon name={repeat === 'one' ? 'repeatOne' : 'repeat'} />
    </button>
  )
}

/**
 * Where playback is in the current Song: a filled track with no thumb. Dragging moves
 * the fill and seeks on release; the keyboard seeks at once. Seeking needs a Song
 * loaded in the player, so a Queue reopened paused can't seek until it resumes.
 */
export function SeekBar({ player }: { player: Player }) {
  const { status, queue, nowPlaying } = player
  // While the bar is dragged: where it is (state, to draw it; ref, to seek on release).
  const [scrub, setScrubState] = useState<number | null>(null)
  const scrubRef = useRef<number | null>(null)
  const setScrub = (value: number | null) => {
    scrubRef.current = value
    setScrubState(value)
  }
  const loaded = status.state !== 'stopped' && status.path !== null
  const duration = (loaded ? status.durationMs : null) ?? nowPlaying?.durationMs ?? null
  const position = loaded ? status.positionMs : queue.positionMs
  const canSeek = loaded && duration !== null && duration > 0
  const shown = Math.min(scrub ?? position, duration ?? 0)

  function startScrub() {
    const from = position
    setScrub(from)
    // The pointer may be released outside the bar.
    window.addEventListener(
      'pointerup',
      () => {
        const to = scrubRef.current
        if (to !== null && to !== from) player.seek(to)
        setScrub(null)
      },
      { once: true },
    )
  }

  return (
    <div className="seek">
      <span className="small muted time">{nowPlaying ? formatDuration(shown) : ''}</span>
      <input
        type="range"
        className="range"
        aria-label="Seek"
        min={0}
        max={duration ?? 0}
        step={1000}
        value={shown}
        disabled={!canSeek}
        style={fillStyle(shown, duration ?? 0)}
        aria-valuetext={`${formatDuration(shown)} of ${formatDuration(duration)}`}
        onPointerDown={startScrub}
        onChange={(e) => {
          const value = Number(e.target.value)
          if (scrub === null) player.seek(value)
          else setScrub(value)
        }}
      />
      <span className="small muted time">{nowPlaying ? formatDuration(duration) : ''}</span>
    </div>
  )
}

export function VolumeControl({ player }: { player: Player }) {
  const percent = Math.round(player.volume * 100)
  return (
    <label className="volume" title={`Volume ${percent}%`}>
      <Icon name={percent === 0 ? 'volumeMuted' : 'volume'} size={16} />
      <input
        type="range"
        className="range"
        aria-label="Volume"
        min={0}
        max={100}
        step={1}
        value={percent}
        aria-valuetext={`${percent}%`}
        style={fillStyle(percent, 100)}
        onChange={(e) => player.setVolume(Number(e.target.value) / 100)}
      />
    </label>
  )
}
