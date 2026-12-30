// The waveform in the player bar, and its choices in Settings → Appearance → Play bar.
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { PlayerStatus } from '../api'
import type { Player } from '../player'
import { SeekBar } from '../shell/PlayerControls'
import { entry, fakePlayer, songRow } from '../shell/testing'
import { DEFAULT_LOOK } from './api'
import type { WaveformSettings } from './api'
import { draw } from './draw'
import { PlayBarSettingsPanel } from './PlayBarSettings'
import { PlayerSeek } from './Waveform'

const { invoke, listeners } = vi.hoisted(() => ({
  invoke: vi.fn(),
  listeners: new Set<(e: { payload: string }) => void>(),
}))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (_: string, handler: (e: { payload: string }) => void) => {
    listeners.add(handler)
    return () => listeners.delete(handler)
  },
}))
// jsdom draws nothing; draw.test.ts covers it.
vi.mock('./draw', () => ({
  draw: vi.fn(),
  paletteOf: () => ({}),
  keepDrawn: (_: Element, redraw: () => void) => {
    redraw()
    return () => {}
  },
}))

let saved: WaveformSettings
let failSave: boolean
/** What the worker has ready: a Song's id and its first byte, to tell them apart. */
let ready: Map<string, number>
/** Answers held back, by Song. */
let slow: Map<string, Promise<void>>

beforeEach(() => {
  saved = { ...DEFAULT_LOOK, on: true }
  failSave = false
  ready = new Map()
  slow = new Map()
  listeners.clear()
  vi.mocked(draw).mockClear()
  invoke.mockReset()
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    switch (cmd) {
      case 'waveform_settings':
        return saved
      case 'waveform_save_settings':
        if (failSave) throw 'device.json is read-only'
        saved = args!.settings as WaveformSettings
        return null
      case 'waveform': {
        const song = args!.song as string
        const mark = ready.get(song)
        await slow.get(song)
        return mark === undefined ? new ArrayBuffer(0) : new Uint8Array(5760).fill(mark).buffer
      }
      default:
        throw new Error(`unexpected command ${cmd}`)
    }
  })
  HTMLElement.prototype.setPointerCapture = () => {}
  // 0 to 1000 px, as wide as the Song is long in tenths of a second.
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 1000, 24))
})
afterEach(() => {
  vi.restoreAllMocks()
  vi.useRealTimers()
})

const asked = (cmd: string) => invoke.mock.calls.filter(([c]) => c === cmd)
const waveform = () => document.querySelector<HTMLElement>('.waveform')
const plain = () => document.querySelector<HTMLInputElement>('input.range')
const announce = (song: string) => act(async () => listeners.forEach((l) => l({ payload: song })))
/** The mark of the waveform last drawn. */
const drawn = () => Math.round(Math.sqrt(vi.mocked(draw).mock.lastCall![1].peak[0]) * 255)

function playing(id = 's1', status: Partial<PlayerStatus> = {}): Player {
  const player = fakePlayer({ entries: [entry(1)], current: songRow(id, id, { durationMs: 200_000 }), status: 'playing' })
  // Paused, so nothing moves by itself.
  player.status = {
    ...player.status,
    state: 'paused',
    path: `/music/${id}.flac`,
    positionMs: 65_000,
    durationMs: 200_000,
    ...status,
  }
  return player
}

/** Renders the seek bar's place with the waveform of `s1` showing. */
async function showing(player = playing()) {
  ready.set('s1', 10)
  const view = render(<PlayerSeek player={player} />)
  await waitFor(() => expect(waveform()).toBeInTheDocument())
  return { ...view, player, slider: waveform()! }
}

describe('The waveform in the player bar', () => {
  it('is off by default: the player bar is the same as without it, and nothing is asked', async () => {
    saved = { ...DEFAULT_LOOK, on: false }
    ready.set('s1', 10)
    const off = render(<PlayerSeek player={playing()} />)
    await waitFor(() => expect(asked('waveform_settings')).toHaveLength(1))
    await act(async () => {})
    const html = off.container.innerHTML
    off.unmount()
    expect(render(<SeekBar player={playing()} />).container.innerHTML).toBe(html)
    expect(asked('waveform')).toHaveLength(0)
    expect(listeners.size).toBe(0)
  })

  it('shows the plain seek bar in the same height until the waveform is ready', async () => {
    saved.height = 'tall'
    render(<PlayerSeek player={playing()} />)
    await waitFor(() => expect(listeners.size).toBe(1))
    expect(waveform()).toBeNull()
    expect(plain()).toBeEnabled()
    expect(plain()!.closest('.seek')).toHaveStyle({ height: '36px' })

    ready.set('s1', 10)
    await announce('s1')
    expect(waveform()).toBeInTheDocument()
    expect(plain()).toBeNull()
    expect(waveform()!.closest('.seek')).toHaveStyle({ height: '36px' })
  })

  it("never shows another Song's waveform, however late one arrives", async () => {
    let arrive = () => {}
    slow.set('s1', new Promise((resolve) => (arrive = resolve)))
    ready.set('s1', 10)
    const { rerender } = render(<PlayerSeek player={playing('s1')} />)
    await waitFor(() => expect(asked('waveform').length).toBeGreaterThan(0))
    rerender(<PlayerSeek player={playing('s2')} />)
    await act(async () => arrive())
    await announce('s1')
    expect(waveform()).toBeNull()

    ready.set('s2', 20)
    await announce('s2')
    expect(waveform()).toBeInTheDocument()
    expect(drawn()).toBe(20)

    rerender(<PlayerSeek player={playing('s3')} />)
    expect(waveform()).toBeNull()
  })

  it("has the next Song's waveform there when it starts", async () => {
    const { rerender } = await showing()
    ready.set('s2', 20)
    await announce('s2')
    expect(drawn()).toBe(10)
    rerender(<PlayerSeek player={playing('s2')} />)
    expect(waveform()).toBeInTheDocument()
    expect(drawn()).toBe(20)
  })

  it('is a slider with its value in words', async () => {
    const { slider } = await showing()
    expect(screen.getByRole('slider', { name: 'Seek' })).toBe(slider)
    expect(slider).toHaveAttribute('aria-valuetext', '1:05 of 3:20')
    expect(slider).toHaveAttribute('aria-valuenow', '65000')
    expect(slider).toHaveAttribute('aria-valuemax', '200000')
    expect(slider.tabIndex).toBe(0)
  })

  it('seeks to a click', async () => {
    const { slider, player } = await showing()
    fireEvent.pointerDown(slider, { button: 0, clientX: 500 })
    fireEvent.pointerUp(slider, { clientX: 500 })
    expect(player.seek).toHaveBeenCalledExactlyOnceWith(100_000)
  })

  it('moves the played part while dragging, and seeks once, on release', async () => {
    const { slider, player } = await showing()
    fireEvent.pointerDown(slider, { button: 0, clientX: 325 })
    fireEvent.pointerMove(slider, { clientX: 400 })
    fireEvent.pointerMove(slider, { clientX: 750 })
    expect(player.seek).not.toHaveBeenCalled()
    expect(slider).toHaveAttribute('aria-valuetext', '2:30 of 3:20')
    const [rest, played] = slider.querySelectorAll('canvas')
    expect(rest.style.clipPath).toMatch(/ 75%\)$/)
    expect(played.style.clipPath).toMatch(/calc\(100% - 75%\)|\b25%/)

    fireEvent.pointerUp(slider, { clientX: 750 })
    expect(player.seek).toHaveBeenCalledExactlyOnceWith(150_000)
  })

  it("doesn't seek in the next Song when one ends during a drag", async () => {
    const { slider, rerender } = await showing()
    fireEvent.pointerDown(slider, { button: 0, clientX: 500 })
    ready.set('s2', 20)
    await announce('s2')
    const next = playing('s2')
    rerender(<PlayerSeek player={next} />)
    expect(waveform()).toHaveAttribute('aria-valuetext', '1:05 of 3:20')
    fireEvent.pointerUp(waveform()!, { clientX: 500 })
    expect(next.seek).not.toHaveBeenCalled()
  })

  it('shows the time under the pointer', async () => {
    const { slider } = await showing()
    fireEvent.pointerMove(slider, { clientX: 250 })
    expect(screen.getByText('0:50')).toHaveClass('waveform-time')
    fireEvent.pointerLeave(slider)
    expect(screen.queryByText('0:50')).toBeNull()
  })

  it('seeks with the keyboard', async () => {
    const { slider, player } = await showing()
    for (const [key, to] of [
      ['ArrowRight', 70_000],
      ['ArrowUp', 70_000],
      ['ArrowLeft', 60_000],
      ['ArrowDown', 60_000],
      ['PageUp', 95_000],
      ['PageDown', 35_000],
      ['Home', 0],
      ['End', 199_000],
    ] as const) {
      await act(async () => fireEvent.keyDown(slider, { key }))
      expect(player.seek, key).toHaveBeenLastCalledWith(to)
    }
    vi.mocked(player.seek).mockClear()
    fireEvent.keyDown(slider, { key: 'ArrowRight', metaKey: true })
    fireEvent.keyDown(slider, { key: 'a' })
    expect(player.seek).not.toHaveBeenCalled()
  })

  it('adds up quick key presses while the player catches up', async () => {
    const { slider, player } = await showing()
    const done: (() => void)[] = []
    vi.mocked(player.seek).mockImplementation(() => new Promise((resolve) => done.push(resolve)))
    fireEvent.keyDown(slider, { key: 'ArrowRight' })
    fireEvent.keyDown(slider, { key: 'ArrowRight' })
    fireEvent.keyDown(slider, { key: 'PageUp' })
    expect(vi.mocked(player.seek).mock.calls).toEqual([[70_000], [75_000], [105_000]])
    // The first answer doesn't pull the playhead back.
    await act(async () => done[0]())
    expect(slider).toHaveAttribute('aria-valuetext', '1:45 of 3:20')
    await act(async () => done[2]())
    expect(slider).toHaveAttribute('aria-valuetext', '1:05 of 3:20')
  })

  it("can't seek in a Queue reopened paused, but shows its waveform and place", async () => {
    const song = songRow('s1', 'One', { durationMs: 200_000 })
    const { slider, player } = await showing(fakePlayer({ entries: [entry(1)], current: song, positionMs: 30_000 }))
    expect(slider).toHaveAttribute('aria-disabled', 'true')
    expect(slider).toHaveAttribute('aria-valuetext', '0:30 of 3:20')
    expect(slider.tabIndex).toBe(-1)
    fireEvent.pointerDown(slider, { button: 0, clientX: 500 })
    fireEvent.pointerUp(slider, { clientX: 500 })
    fireEvent.keyDown(slider, { key: 'ArrowRight' })
    expect(player.seek).not.toHaveBeenCalled()
  })

  it('shows a Song of unknown length without a playhead', async () => {
    const player = playing('s1', { durationMs: null })
    player.nowPlaying = songRow('s1', 'One', { durationMs: null })
    const { slider } = await showing(player)
    expect(slider).toHaveAttribute('aria-disabled', 'true')
    expect(slider.querySelector('.waveform-playhead')).toBeNull()
  })

  it('moves the playhead between statuses without drawing again', async () => {
    const { slider, rerender } = await showing()
    const times = vi.mocked(draw).mock.calls.length
    vi.useFakeTimers()
    rerender(<PlayerSeek player={playing('s1', { state: 'playing' })} />)
    act(() => vi.advanceTimersByTime(2_000))
    expect(slider).toHaveAttribute('aria-valuetext', '1:07 of 3:20')
    expect(draw).toHaveBeenCalledTimes(times)
  })

  it('keeps the plain bar while it is held, and the focus when the waveform comes', async () => {
    render(<PlayerSeek player={playing()} />)
    await waitFor(() => expect(listeners.size).toBe(1))
    act(() => plain()!.focus())
    fireEvent.pointerDown(plain()!)
    ready.set('s1', 10)
    await announce('s1')
    expect(waveform()).toBeNull()
    act(() => void fireEvent.pointerUp(window))
    expect(waveform()).toHaveFocus()
  })
})

describe('Settings → Appearance → Play bar', () => {
  const toggle = () => screen.findByRole('switch', { name: "Show the song's waveform" })
  const reset = () => screen.queryByRole('button', { name: 'Reset to defaults' })

  it('is off by default, with only the switch to see', async () => {
    saved = { ...DEFAULT_LOOK, on: false }
    render(<PlayBarSettingsPanel />)
    expect(await toggle()).not.toBeChecked()
    expect(screen.queryAllByRole('radiogroup')).toHaveLength(0)
    expect(reset()).toBeNull()

    await userEvent.click(await toggle())
    expect(screen.getAllByRole('radiogroup')).toHaveLength(4)
    await waitFor(() => expect(saved.on).toBe(true))
  })

  it('applies every choice at once and saves it', async () => {
    ready.set('s1', 10)
    render(
      <>
        <PlayBarSettingsPanel />
        <PlayerSeek player={playing()} />
      </>,
    )
    await waitFor(() => expect(waveform()).toBeInTheDocument())
    for (const [group, label, key, value] of [
      ['Colours', 'DJ blend', 'colours', 'dj'],
      ['Colours', 'Three layers', 'colours', 'layers'],
      ['Colours', 'One colour', 'colours', 'accent'],
      ['Shape', 'Filled', 'shape', 'filled'],
      ['Sides', 'Mirrored', 'sides', 'mirrored'],
      ['Height', 'Tall', 'height', 'tall'],
    ] as const) {
      const radios = within(screen.getByRole('radiogroup', { name: group }))
      await userEvent.click(radios.getByRole('radio', { name: label }))
      expect(vi.mocked(draw).mock.lastCall![2], label).toMatchObject({ [key]: value })
      await waitFor(() => expect(saved, label).toMatchObject({ [key]: value }))
    }
    expect(waveform()!.closest('.seek')).toHaveStyle({ height: '36px' })
    expect(saved).toEqual({ on: true, colours: 'accent', shape: 'filled', sides: 'mirrored', height: 'tall' })
  })

  it('resets the four choices and leaves the waveform on', async () => {
    saved = { on: true, colours: 'dj', shape: 'filled', sides: 'mirrored', height: 'short' }
    render(<PlayBarSettingsPanel />)
    await toggle()
    expect(reset()).toBeEnabled()
    await userEvent.click(reset()!)
    await waitFor(() => expect(saved).toEqual({ ...DEFAULT_LOOK, on: true }))
    expect(reset()).toBeDisabled()
    expect(await toggle()).toBeChecked()
  })

  it('says when a choice could not be saved', async () => {
    failSave = true
    render(<PlayBarSettingsPanel />)
    await userEvent.click(await toggle())
    expect(await screen.findByRole('alert')).toHaveTextContent('device.json is read-only')
  })
})

describe('Layout', () => {
  const css = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8').replace(/\r\n/g, '\n')
  const sheet = css('./waveform.css')
  const rule = (selector: string) => sheet.split(`\n${selector} {`)[1].split('}')[0]

  it('fits the smallest window: the waveform takes what is left between the times', () => {
    expect(rule('.waveform')).toMatch(/flex:\s*1/)
    expect(rule('.waveform')).toMatch(/min-width:\s*0/)
    expect(rule('.seek-place .seek')).toMatch(/max-width:\s*820px/)
  })

  it('keeps the usual height with a medium waveform', () => {
    const bar = rule('.player-bar.with-waveform')
    expect(bar).toMatch(/min-height:\s*84px/)
    // Border, padding, buttons, gap and waveform.
    expect(1 + 2 * 4 + 42 + 4 + 24).toBeLessThanOrEqual(84)
  })

  it('has the same colours for the dark theme, pinned or not', () => {
    const colours = (part: string) => part.match(/--wave-[\w-]+: #[0-9a-f]{6}/g)
    const [light, os, pinned] = sheet.split(/^\s*:root[^{]*\{/m).slice(1).map((p) => colours(p.split('}')[0]))
    expect(light).toHaveLength(6)
    expect(os).toHaveLength(6)
    expect(os).toEqual(pinned)
  })
})
