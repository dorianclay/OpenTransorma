// Back and Forward return to where a page was scrolled (#137). The router keeps a
// snapshot per history entry (routes.ts, `scrolls`); a page's scrollers opt in with
// `useScrollRestore`: the page itself (the `ScrollPage` around it, ScrollPage.tsx),
// a virtualized list (its first visible row and how far into it), a Home shelf
// (sideways). A snapshot is put back once, when the page says its data is there (`ready`), so a
// virtualized list lands on the same rows; a new navigation has no snapshot and so
// starts at the top.
import { createContext, useContext, useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { RefObject } from 'react'
import type { Virtualizer } from '@tanstack/react-virtual'
import { RouterContext } from './routes'
import type { ScrollSnapshot } from './routes'

/** How long a restore waits for content still arriving (e.g. a Crate section's items) to make room. */
const SETTLE_MS = 2000

/** The element the page is drawn in (ScrollPage.tsx). */
export const PageContext = createContext<RefObject<HTMLElement | null> | null>(null)

type Options = {
  /** The element that scrolls; the page itself when left out. */
  element?: RefObject<HTMLElement | null>
  /** The list's virtualizer, if it is virtualized: its position is kept by row. */
  virtualizer?: Virtualizer<HTMLDivElement, Element>
}

function apply(el: HTMLElement, saved: ScrollSnapshot, virtualizer: Options['virtualizer']): number {
  let top = saved.top
  if (saved.row && virtualizer) {
    const at = virtualizer.getOffsetForIndex(saved.row.index, 'start')
    if (at) top = at[0] + saved.row.offset
  }
  el.scrollTop = top
  el.scrollLeft = saved.left
  return top
}

/**
 * Keeps where a scroller is, under `key` (unique on the page), for this history entry,
 * and puts it back when the page is shown again by Back or Forward, once `ready`.
 * Returns whether there is a position to put back, so a page can skip scrolling to
 * something it highlights.
 */
export function useScrollRestore(key: string, ready: boolean, { element, virtualizer }: Options = {}): boolean {
  const router = useContext(RouterContext)
  const page = useContext(PageContext)
  const target = element ?? page
  // The entry this page was opened for, and what was kept for it.
  const [entry] = useState(() => router?.entry)
  const [saved] = useState(() => (entry === undefined ? undefined : router?.scrolls.get(entry)?.get(key)))
  // 'waiting' for `ready`, 'settling' while content may still grow, then 'done'.
  const phase = useRef<'waiting' | 'settling' | 'done'>('waiting')
  const stopSettling = useRef<(() => void) | null>(null)
  useEffect(() => () => stopSettling.current?.(), [])

  // Before paint when the element is already there (it is the hook's own); the page
  // element's ref is only set after its children's layout effects, so try again then.
  useLayoutEffect(() => restore())
  useEffect(() => restore())

  function restore() {
    if (phase.current !== 'waiting' || !ready) return
    const el = target?.current
    if (!el) return
    if (!saved) {
      phase.current = 'done'
      return
    }
    const want = apply(el, saved, virtualizer)
    if (Math.abs(el.scrollTop - want) <= 1 || typeof MutationObserver === 'undefined') {
      phase.current = 'done'
      return
    }
    // Not enough to scroll yet: try again as the content grows, until the user scrolls.
    phase.current = 'settling'
    const finish = () => {
      phase.current = 'done'
      stopSettling.current = null
      observer.disconnect()
      clearTimeout(timer)
      for (const type of ['wheel', 'pointerdown', 'keydown', 'touchstart']) el.removeEventListener(type, finish)
    }
    const observer = new MutationObserver(() => {
      if (Math.abs(apply(el, saved, virtualizer) - el.scrollTop) <= 1) finish()
    })
    observer.observe(el, { childList: true, subtree: true })
    const timer = setTimeout(finish, SETTLE_MS)
    for (const type of ['wheel', 'pointerdown', 'keydown', 'touchstart']) el.addEventListener(type, finish)
    stopSettling.current = finish
  }

  // Keep the position as it changes; nothing is kept until it was put back.
  useEffect(() => {
    const el = target?.current
    if (!el || !router || entry === undefined) return
    const { scrolls } = router
    const save = () => {
      if (phase.current !== 'done') return
      let kept = scrolls.get(entry)
      if (!kept) scrolls.set(entry, (kept = new Map()))
      const top = el.scrollTop
      const item = virtualizer?.getVirtualItemForOffset(top)
      kept.set(key, {
        top,
        left: el.scrollLeft,
        row: item ? { index: item.index, offset: top - item.start } : undefined,
      })
    }
    el.addEventListener('scroll', save, { passive: true })
    return () => el.removeEventListener('scroll', save)
  }, [target, router, entry, key, virtualizer, ready])

  return saved !== undefined
}
