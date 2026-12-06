import { fireEvent, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it } from 'vitest'
import type { Player } from '../player'
import { RepeatButton, SeekBar, ShuffleButton, VolumeControl } from './PlayerControls'
import { entry, fakePlayer, songRow } from './testing'

const song = songRow('s1', 'One', { durationMs: 200_000 })

function playing(over: Partial<Player> = {}): Player {
  const player = fakePlayer({ entries: [entry(1)], current: song, status: 'playing' }, over)
  player.status = { ...player.status, state: 'playing', path: '/music/s1.flac', positionMs: 65_000, durationMs: 200_000 }
  return player
}

describe('Player controls', () => {
  it('turns shuffle on and off', async () => {
    const off = fakePlayer()
    const { unmount } = render(<ShuffleButton player={off} />)
    const button = screen.getByRole('button', { name: 'Shuffle' })
    expect(button).toHaveAttribute('aria-pressed', 'false')
    await userEvent.click(button)
    expect(off.setShuffle).toHaveBeenCalledWith(true)
    unmount()

    const on = fakePlayer({ shuffle: true })
    render(<ShuffleButton player={on} />)
    await userEvent.click(screen.getByRole('button', { name: 'Shuffle' }))
    expect(on.setShuffle).toHaveBeenCalledWith(false)
  })

  it('cycles repeat: off, the whole Queue, one Song', async () => {
    for (const [repeat, label, next] of [
      ['off', 'Repeat: Off', 'all'],
      ['all', 'Repeat: All', 'one'],
      ['one', 'Repeat: One', 'off'],
    ] as const) {
      const player = fakePlayer({ repeat })
      const { unmount } = render(<RepeatButton player={player} />)
      await userEvent.click(screen.getByRole('button', { name: label }))
      expect(player.setRepeat).toHaveBeenCalledWith(next)
      unmount()
    }
  })

  it('shows where playback is and seeks from the keyboard at once', () => {
    const player = playing()
    render(<SeekBar player={player} />)
    const seek = screen.getByRole('slider', { name: 'Seek' })
    expect(seek).toBeEnabled()
    expect(seek).toHaveValue('65000')
    expect(seek).toHaveAttribute('aria-valuetext', '1:05 of 3:20')
    expect(screen.getByText('1:05')).toBeInTheDocument()
    expect(screen.getByText('3:20')).toBeInTheDocument()

    fireEvent.change(seek, { target: { value: '120000' } })
    expect(player.seek).toHaveBeenCalledWith(120000)
  })

  it('seeks once, on release, when the thumb is dragged', () => {
    const player = playing()
    render(<SeekBar player={player} />)
    const seek = screen.getByRole('slider', { name: 'Seek' })

    fireEvent.pointerDown(seek)
    fireEvent.change(seek, { target: { value: '90000' } })
    fireEvent.change(seek, { target: { value: '100000' } })
    expect(player.seek).not.toHaveBeenCalled()
    expect(screen.getByText('1:40')).toBeInTheDocument()

    fireEvent.pointerUp(window)
    expect(player.seek).toHaveBeenCalledTimes(1)
    expect(player.seek).toHaveBeenCalledWith(100000)
  })

  it("can't seek until a Song is loaded", () => {
    // Reopened paused: the Queue knows where it was, the player has nothing yet.
    render(<SeekBar player={fakePlayer({ entries: [entry(1)], current: song, positionMs: 30_000 })} />)
    const seek = screen.getByRole('slider', { name: 'Seek' })
    expect(seek).toBeDisabled()
    expect(seek).toHaveValue('30000')
  })

  it('sets the volume', () => {
    const player = fakePlayer({}, { volume: 0.8 })
    render(<VolumeControl player={player} />)
    const volume = screen.getByRole('slider', { name: 'Volume' })
    expect(volume).toHaveValue('80')

    fireEvent.change(volume, { target: { value: '25' } })
    expect(player.setVolume).toHaveBeenCalledWith(0.25)
  })

  it('fills the seek and volume tracks up to their value, as they have no thumb', () => {
    const player = playing({ volume: 0.8 })
    render(
      <>
        <SeekBar player={player} />
        <VolumeControl player={player} />
      </>,
    )
    const seek = screen.getByRole('slider', { name: 'Seek' })
    expect(seek).toHaveClass('range')
    // 65 s of 200 s.
    expect(seek.style.getPropertyValue('--fill')).toBe('32.5%')
    const volume = screen.getByRole('slider', { name: 'Volume' })
    expect(volume).toHaveClass('range')
    expect(volume.style.getPropertyValue('--fill')).toBe('80%')

    // Dragging moves the fill before it seeks.
    fireEvent.pointerDown(seek)
    fireEvent.change(seek, { target: { value: '100000' } })
    expect(seek.style.getPropertyValue('--fill')).toBe('50%')
    fireEvent.pointerUp(window)
  })

  it('leaves an unknown length empty', () => {
    render(<SeekBar player={fakePlayer()} />)
    expect(screen.getByRole('slider', { name: 'Seek' }).style.getPropertyValue('--fill')).toBe('0%')
  })
})
