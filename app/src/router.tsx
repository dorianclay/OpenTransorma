// A small in-memory router: the provider that holds history, desktop-style
// back/forward shortcuts, and jump-links. Routes themselves are in routes.ts.
import { useCallback, useEffect, useMemo, useReducer, useState } from 'react'
import type { AnchorHTMLAttributes, MouseEvent, ReactNode } from 'react'
import { isEditable } from './keys'
import { itemMenu, itemOf } from './menus/items'
import type { Route, ScrollSnapshots } from './routes'
import { HOME, RouterContext, reduce, routePath, startHistory, useRouter } from './routes'

export function RouterProvider({ initial = HOME, children }: { initial?: Route; children: ReactNode }) {
  const [state, dispatch] = useReducer(reduce, initial, startHistory)
  const [scrolls] = useState<ScrollSnapshots>(() => new Map())
  // Forget the positions of entries no longer in history.
  useEffect(() => {
    for (const key of scrolls.keys()) if (!state.keys.includes(key)) scrolls.delete(key)
  }, [scrolls, state.keys])
  const navigate = useCallback((route: Route) => dispatch({ type: 'navigate', route }), [])
  const back = useCallback(() => dispatch({ type: 'back' }), [])
  const forward = useCallback(() => dispatch({ type: 'forward' }), [])
  const router = useMemo(
    () => ({
      route: state.entries[state.index],
      entry: state.keys[state.index],
      scrolls,
      navigate,
      back,
      forward,
      canGoBack: state.index > 0,
      canGoForward: state.index < state.entries.length - 1,
    }),
    [state, scrolls, navigate, back, forward],
  )
  useHistoryShortcuts(back, forward)
  return <RouterContext value={router}>{children}</RouterContext>
}

/**
 * Back/forward from the keyboard and mouse, the way desktop apps do it:
 * Cmd+[ / Cmd+] (macOS), Alt+Left / Alt+Right (Windows, Linux), and the
 * mouse's side buttons.
 */
function useHistoryShortcuts(back: () => void, forward: () => void) {
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      const bracket = e.metaKey && !e.altKey && !e.ctrlKey && !e.shiftKey
      const arrow = e.altKey && !e.metaKey && !e.ctrlKey && !e.shiftKey && !isEditable(e.target)
      if ((bracket && e.key === '[') || (arrow && e.key === 'ArrowLeft')) {
        e.preventDefault()
        back()
      } else if ((bracket && e.key === ']') || (arrow && e.key === 'ArrowRight')) {
        e.preventDefault()
        forward()
      }
    }
    function onMouse(e: globalThis.MouseEvent) {
      if (e.button === 3) back()
      else if (e.button === 4) forward()
    }
    window.addEventListener('keydown', onKey)
    window.addEventListener('mouseup', onMouse)
    return () => {
      window.removeEventListener('keydown', onKey)
      window.removeEventListener('mouseup', onMouse)
    }
  }, [back, forward])
}

/**
 * A jump-link to any route. Renders a real link so it is focusable and opens
 * with Enter; the click is handled in-app rather than by the webview. A link to an
 * Album, Artist, Genre, Style or Song has that item's menu, unless `menu` is false: a
 * link inside a Song row leaves the right-click to the row.
 */
export function Link({
  to,
  className,
  children,
  menu = true,
  ...rest
}: { to: Route; className?: string; children: ReactNode; menu?: boolean } & Omit<
  AnchorHTMLAttributes<HTMLAnchorElement>,
  'href' | 'onClick' | 'onContextMenu'
>) {
  const { navigate } = useRouter()
  function onClick(e: MouseEvent<HTMLAnchorElement>) {
    e.preventDefault()
    // A link inside a clickable row (e.g. an Artist in a Song row) must not
    // also trigger the row.
    e.stopPropagation()
    navigate(to)
  }
  const item = menu ? itemOf(to) : null
  return (
    <a
      href={`#${routePath(to)}`}
      className={className ?? 'jump'}
      onClick={onClick}
      onContextMenu={item ? itemMenu(item) : undefined}
      {...rest}
    >
      {children}
    </a>
  )
}
