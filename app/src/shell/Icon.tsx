// The app's icons (#159): Heroicons v2, solid, 24 px set (https://heroicons.com, MIT
// licence, © Tailwind Labs). They fill with the current text colour. Where Heroicons
// has no match, an icon is composed from Heroicons parts (see COMPOSED below).
import ArrowDownIcon from '@heroicons/react/24/solid/ArrowDownIcon'
import ArrowPathRoundedSquareIcon from '@heroicons/react/24/solid/ArrowPathRoundedSquareIcon'
import ArrowUpIcon from '@heroicons/react/24/solid/ArrowUpIcon'
import ArrowsRightLeftIcon from '@heroicons/react/24/solid/ArrowsRightLeftIcon'
import BackwardIcon from '@heroicons/react/24/solid/BackwardIcon'
import Bars2Icon from '@heroicons/react/24/solid/Bars2Icon'
import ChevronDownIcon from '@heroicons/react/24/solid/ChevronDownIcon'
import ChevronLeftIcon from '@heroicons/react/24/solid/ChevronLeftIcon'
import ChevronRightIcon from '@heroicons/react/24/solid/ChevronRightIcon'
import Cog6ToothIcon from '@heroicons/react/24/solid/Cog6ToothIcon'
import FolderIcon from '@heroicons/react/24/solid/FolderIcon'
import ForwardIcon from '@heroicons/react/24/solid/ForwardIcon'
import MagnifyingGlassIcon from '@heroicons/react/24/solid/MagnifyingGlassIcon'
import PauseIcon from '@heroicons/react/24/solid/PauseIcon'
import PlayIcon from '@heroicons/react/24/solid/PlayIcon'
import QueueListIcon from '@heroicons/react/24/solid/QueueListIcon'
import SpeakerWaveIcon from '@heroicons/react/24/solid/SpeakerWaveIcon'
import SpeakerXMarkIcon from '@heroicons/react/24/solid/SpeakerXMarkIcon'
import WindowIcon from '@heroicons/react/24/solid/WindowIcon'
import XMarkIcon from '@heroicons/react/24/solid/XMarkIcon'
import type { ComponentType, ReactNode, SVGProps } from 'react'

type Heroicon = ComponentType<SVGProps<SVGSVGElement>>

/** Icons Heroicons has as they are. */
const HEROICONS = {
  back: ChevronLeftIcon,
  forward: ChevronRightIcon,
  expand: ChevronRightIcon,
  collapse: ChevronDownIcon,
  search: MagnifyingGlassIcon,
  play: PlayIcon,
  pause: PauseIcon,
  previous: BackwardIcon,
  next: ForwardIcon,
  folder: FolderIcon,
  shuffle: ArrowsRightLeftIcon,
  repeat: ArrowPathRoundedSquareIcon,
  volume: SpeakerWaveIcon,
  volumeMuted: SpeakerXMarkIcon,
  close: XMarkIcon,
  settings: Cog6ToothIcon,
  queue: QueueListIcon,
  grip: Bars2Icon,
  sortUp: ArrowUpIcon,
  sortDown: ArrowDownIcon,
} satisfies Record<string, Heroicon>

/** A Heroicon drawn inside a 24×24 box, moved by an SVG transform. */
const part = (Glyph: Heroicon, transform?: string) => (
  <g transform={transform}>
    <Glyph width={24} height={24} />
  </g>
)

/**
 * Icons Heroicons has no match for, composed from its parts:
 * - sidebarLeft/Right: the Window icon turned on its side, its title strip becoming
 *   the sidebar on that edge (its three dots stay at the top).
 * - repeatOne: the repeat loop with a "1" in the middle, drawn at the set's 1.5 stroke.
 */
const COMPOSED = {
  // (x, y) → (y, x): the strip along the top goes to the left edge.
  sidebarLeft: part(WindowIcon, 'matrix(0 1 1 0 0 0)'),
  // (x, y) → (24 − y, x): the strip goes to the right edge.
  sidebarRight: part(WindowIcon, 'matrix(0 1 -1 0 24 0)'),
  repeatOne: (
    <>
      {part(ArrowPathRoundedSquareIcon)}
      <path
        fillRule="evenodd"
        clipRule="evenodd"
        d="M12.75 9.75a.75.75 0 0 0-1.28-.53l-1.5 1.5a.75.75 0 1 0 1.06 1.06l.22-.22v2.69a.75.75 0 0 0 1.5 0v-4.5Z"
      />
    </>
  ),
} satisfies Record<string, ReactNode>

export type IconName = keyof typeof HEROICONS | keyof typeof COMPOSED

export function Icon({ name, size = 18 }: { name: IconName; size?: number }) {
  const common = { width: size, height: size, 'aria-hidden': true, focusable: false, 'data-icon': name } as const
  if (name in COMPOSED) {
    return (
      <svg viewBox="0 0 24 24" fill="currentColor" {...common}>
        {COMPOSED[name as keyof typeof COMPOSED]}
      </svg>
    )
  }
  const Glyph = HEROICONS[name as keyof typeof HEROICONS]
  return <Glyph {...common} />
}
