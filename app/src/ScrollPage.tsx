// The element a page is drawn in, and scrolls in unless its list fills it. Pages
// restore its scroll position on Back and Forward with `useScrollRestore` (scroll.ts).
import { useRef } from 'react'
import type { ReactNode } from 'react'
import { PageContext } from './scroll'

export function ScrollPage({ className, children }: { className: string; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null)
  return (
    <PageContext value={ref}>
      <div ref={ref} className={className}>
        {children}
      </div>
    </PageContext>
  )
}
