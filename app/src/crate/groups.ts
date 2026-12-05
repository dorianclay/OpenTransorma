// Extra groups of the Crate page that don't come from `crate_overview`, such as
// "Suggested tags" (#109, built on #108's metadata lookup). A group renders itself,
// fetching its own items, and is shown after the section it names, with the same
// collapsible header. Its items aren't counted in the section or the badge.
import { createElement } from 'react'
import type { ReactNode } from 'react'
import type { Section } from './api'
import { SuggestedTags } from './Suggestions'
import { useSuggestionCount } from './suggestionsRead'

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

/** Online lookup's suggestions for Songs with Tag gaps (#109). */
const SUGGESTED_TAGS: CrateGroup = {
  id: 'suggested_tags',
  title: 'Suggested tags',
  after: 'tag_gaps',
  useCount: useSuggestionCount,
  render: ({ readOnly }) => createElement(SuggestedTags, { readOnly }),
}

/** Registered groups, in order. */
export const CRATE_GROUPS: CrateGroup[] = [SUGGESTED_TAGS]
