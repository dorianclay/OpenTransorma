// The webview's own menu (open link, copy image, reload…) never shows, except in text
// fields, which keep theirs for cut, copy and paste. And menus open from the keyboard:
// the menu key and Shift+F10 act as a right-click on what has the focus.
import { useEffect } from 'react'

/** `<input>` types that hold no text to cut, copy or paste. */
const NOT_TEXT = new Set(['button', 'checkbox', 'color', 'file', 'hidden', 'image', 'radio', 'range', 'reset', 'submit'])

export function inTextField(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false
  const field = target.closest('input, textarea, [contenteditable]')
  if (field instanceof HTMLInputElement) return !NOT_TEXT.has(field.type)
  return field !== null && field.getAttribute('contenteditable') !== 'false'
}

export const isMenuKey = (e: { key: string; shiftKey: boolean }) =>
  e.key === 'ContextMenu' || (e.key === 'F10' && e.shiftKey)

/** Where a menu opened from the keyboard goes: just under the element it is for. */
export function menuPointOf(element: Element) {
  const box = element.getBoundingClientRect()
  return { x: box.left + 24, y: box.bottom }
}

function onContextMenu(e: MouseEvent) {
  if (!inTextField(e.target)) e.preventDefault()
}

function onKeyDown(e: KeyboardEvent) {
  if (!isMenuKey(e) || e.defaultPrevented || inTextField(e.target)) return
  // Or some webviews would send a right-click of their own.
  e.preventDefault()
  const focused = document.activeElement
  if (!focused || focused === document.body || focused.closest('.pl-menu')) return
  const { x, y } = menuPointOf(focused)
  focused.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: x, clientY: y }))
}

/** Mounted once, at the top. */
export function useMenuEvents() {
  useEffect(() => {
    // Capturing, so nothing on the page can keep it from being seen.
    window.addEventListener('contextmenu', onContextMenu, true)
    window.addEventListener('keydown', onKeyDown)
    return () => {
      window.removeEventListener('contextmenu', onContextMenu, true)
      window.removeEventListener('keydown', onKeyDown)
    }
  }, [])
}
