// The Crate tab's count badge: active items in Problems and Needs a decision only
// (#44). Shows the last counts read; never waits for new ones (see store.ts).
import { plural } from './kinds'
import { useCrate } from './store'
import './crate.css'

export function CrateBadge() {
  const { overview } = useCrate()
  const count = overview?.badge ?? 0
  if (count === 0) return null
  return (
    <span className="crate-badge" title={`${plural(count, 'item')} need${count === 1 ? 's' : ''} a look`}>
      {count > 999 ? '999+' : count}
    </span>
  )
}
