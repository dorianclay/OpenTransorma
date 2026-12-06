import ArrowPathRoundedSquareIcon from '@heroicons/react/24/solid/ArrowPathRoundedSquareIcon'
import PlayIcon from '@heroicons/react/24/solid/PlayIcon'
import WindowIcon from '@heroicons/react/24/solid/WindowIcon'
import { render, screen } from '@testing-library/react'
import { describe, expect, it } from 'vitest'
import { Icon } from './Icon'
import type { IconName } from './Icon'
import { VolumeControl } from './PlayerControls'
import { fakePlayer } from './testing'

const NAMES: IconName[] = [
  'back',
  'forward',
  'expand',
  'collapse',
  'search',
  'sidebarLeft',
  'sidebarRight',
  'play',
  'pause',
  'previous',
  'next',
  'folder',
  'shuffle',
  'repeat',
  'repeatOne',
  'volume',
  'volumeMuted',
  'close',
  'settings',
  'queue',
  'grip',
  'sortUp',
  'sortDown',
]

/** The path data of a Heroicon, drawn on its own. */
function pathsOf(Glyph: typeof PlayIcon): string[] {
  const { container, unmount } = render(<Glyph />)
  const d = [...container.querySelectorAll('path')].map((p) => p.getAttribute('d')!)
  unmount()
  return d
}

describe('Icons', () => {
  it('are solid Heroicons in the current text colour, at the size asked, hidden from screen readers', () => {
    for (const name of NAMES) {
      const { container, unmount } = render(<Icon name={name} size={20} />)
      const svg = container.querySelector('svg')!
      expect(svg).toHaveAttribute('data-icon', name)
      expect(svg).toHaveAttribute('viewBox', '0 0 24 24')
      expect(svg).toHaveAttribute('fill', 'currentColor')
      expect(svg).toHaveAttribute('width', '20')
      expect(svg).toHaveAttribute('height', '20')
      expect(svg).toHaveAttribute('aria-hidden', 'true')
      expect(svg).toHaveAttribute('focusable', 'false')
      // Filled shapes, not the old hand-drawn strokes; every one from the Heroicons set.
      expect(svg).not.toHaveAttribute('stroke')
      expect(container.querySelector('[data-slot="icon"]')).not.toBeNull()
      unmount()
    }
  })

  it('draws the Heroicon itself', () => {
    const { container } = render(<Icon name="play" />)
    expect([...container.querySelectorAll('path')].map((p) => p.getAttribute('d'))).toEqual(pathsOf(PlayIcon))
  })

  it('composes repeat one from the repeat loop and a "1"', () => {
    const { container } = render(<Icon name="repeatOne" />)
    const d = [...container.querySelectorAll('path')].map((p) => p.getAttribute('d')!)
    const loop = pathsOf(ArrowPathRoundedSquareIcon)
    expect(d.slice(0, loop.length)).toEqual(loop)
    expect(d).toHaveLength(loop.length + 1)
  })

  it('turns the Window icon on its side for the sidebars, its strip on that edge', () => {
    for (const [name, transform] of [
      ['sidebarLeft', 'matrix(0 1 1 0 0 0)'],
      ['sidebarRight', 'matrix(0 1 -1 0 24 0)'],
    ] as const) {
      const { container, unmount } = render(<Icon name={name} />)
      expect(container.querySelector('g')).toHaveAttribute('transform', transform)
      expect([...container.querySelectorAll('g path')].map((p) => p.getAttribute('d'))).toEqual(pathsOf(WindowIcon))
      unmount()
    }
  })

  it('shows the muted speaker at no volume', () => {
    const { container, unmount } = render(<VolumeControl player={fakePlayer({}, { volume: 0 })} />)
    expect(container.querySelector('svg')).toHaveAttribute('data-icon', 'volumeMuted')
    unmount()
    render(<VolumeControl player={fakePlayer({}, { volume: 0.5 })} />)
    expect(screen.getByRole('slider', { name: 'Volume' }).parentElement!.querySelector('svg')).toHaveAttribute(
      'data-icon',
      'volume',
    )
  })
})
