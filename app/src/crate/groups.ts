// Extra groups of the Crate page that don't come from `crate_overview`: the place for
// "Suggested tags" (#109, built on #108's metadata lookup). A group renders itself,
// fetching its own items, and is shown after the section it names, with the same
// collapsible header. None is registered yet.
import type { ReactNode } from 'react'
import type { Section } from './api'

export type CrateGroup = {
  /** Stable id: keys the group and remembers whether it is open. */
  id: string
  title: string
  /** Shown just after this section. */
  after: Section
  /** Its count for the header, or null while unknown (nothing shown). */
  useCount: () => number | null
  /** Its items and their fixes. `readOnly`: the Library refuses changes. */
  render: (props: { readOnly: string | null }) => ReactNode
}

/** Registered groups, in order. #109 adds "Suggested tags" (after Tag gaps) here. */
export const CRATE_GROUPS: CrateGroup[] = []
