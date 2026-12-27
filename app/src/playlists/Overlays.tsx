// The toast, dialogs and menus Playlist controls use. Rendered into <body> so they
// show even while the sidebar that owns them is closed.
import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import type { FormEvent, KeyboardEvent, ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { closeDialog, dismissToast, useOverlays } from './store'
import './playlists.css'
import { Icon } from '../shell/Icon'

/** How long a toast stays up. */
export const TOAST_MS = 8000

export function PlaylistOverlays() {
  const { toast, dialog } = useOverlays()
  useEffect(() => {
    if (!toast) return
    const timer = setTimeout(() => dismissToast(toast.id), TOAST_MS)
    return () => clearTimeout(timer)
  }, [toast])
  return createPortal(
    <>
      {dialog && <div key={dialog.id}>{dialog.render(closeDialog)}</div>}
      {toast && (
        <div role="status" className="pl-toast" key={toast.id}>
          <span>{toast.message}</span>
          {toast.undo && (
            <button
              type="button"
              className="button"
              onClick={() => {
                dismissToast(toast.id)
                void toast.undo?.()
              }}
            >
              Undo
            </button>
          )}
          <button
            type="button"
            className="icon-button pl-toast-close"
            aria-label="Dismiss"
            onClick={() => dismissToast(toast.id)}
          >
            <Icon name="close" size={14} />
          </button>
        </div>
      )}
    </>,
    document.body,
  )
}

/** A modal dialog. It takes the focus; Escape or a click outside cancels. */
export function Prompt({
  title,
  children,
  onCancel,
  onSubmit,
  actions,
}: {
  title: string
  children?: ReactNode
  onCancel: () => void
  /** Makes the dialog a form; Enter submits. */
  onSubmit?: () => void
  actions: ReactNode
}) {
  const titleId = useId()
  const ref = useRef<HTMLDivElement>(null)
  // Unless something in it already has the focus: keys must not reach what is behind.
  useEffect(() => {
    if (!ref.current?.contains(document.activeElement)) ref.current?.focus()
  }, [])
  const body = (
    <>
      <h2 id={titleId}>{title}</h2>
      {children}
      <div className="prompt-actions">{actions}</div>
    </>
  )
  return (
    <div
      className="prompt-backdrop"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onCancel()
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="prompt"
        ref={ref}
        tabIndex={-1}
        onKeyDown={(e) => {
          if (e.key === 'Escape') {
            e.stopPropagation()
            onCancel()
          }
        }}
      >
        {onSubmit ? (
          <form
            onSubmit={(e: FormEvent) => {
              e.preventDefault()
              onSubmit()
            }}
          >
            {body}
          </form>
        ) : (
          body
        )}
      </div>
    </div>
  )
}

/** Asks for a name: New Playlist, New folder, Rename. */
export function NameDialog({
  title,
  action,
  initial = '',
  onSubmit,
  close,
}: {
  title: string
  action: string
  initial?: string
  onSubmit: (name: string) => Promise<void>
  close: () => void
}) {
  const [name, setName] = useState(initial)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  async function submit() {
    if (!name.trim() || busy) return
    setBusy(true)
    try {
      await onSubmit(name.trim())
      close()
    } catch (e) {
      setError(String(e))
      setBusy(false)
    }
  }
  return (
    <Prompt
      title={title}
      onCancel={close}
      onSubmit={submit}
      actions={
        <>
          <button type="button" className="button" onClick={close}>
            Cancel
          </button>
          <button type="submit" className="button pl-primary" disabled={!name.trim() || busy}>
            {action}
          </button>
        </>
      }
    >
      <label className="pl-field">
        Name
        <input autoFocus value={name} onChange={(e) => setName(e.target.value)} onFocus={(e) => e.target.select()} />
      </label>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
    </Prompt>
  )
}

/** "Already in *name* · Add anyway / Skip". */
export function DuplicateDialog({
  name,
  already,
  total,
  onAnswer,
}: {
  name: string
  already: number
  total: number
  onAnswer: (answer: 'addAnyway' | 'skip' | null) => void
}) {
  const message =
    total === 1
      ? 'This song is already in this playlist.'
      : already === total
        ? `All ${total} songs are already in this playlist.`
        : `${already} of these ${total} songs ${already === 1 ? 'is' : 'are'} already in this playlist.`
  return (
    <Prompt
      title={`Already in ${name}`}
      onCancel={() => onAnswer(null)}
      actions={
        <>
          <button type="button" className="button" onClick={() => onAnswer('addAnyway')}>
            Add anyway
          </button>
          <button type="button" className="button pl-primary" autoFocus onClick={() => onAnswer('skip')}>
            Skip
          </button>
        </>
      }
    >
      <p>{message}</p>
    </Prompt>
  )
}

/** How close a menu comes to the window's edges. */
const MENU_MARGIN = 8

/** Where a menu `size` long that wants to start at `at` goes, to end inside `room`. */
const fit = (at: number, size: number, room: number) =>
  Math.max(MENU_MARGIN, Math.min(at, room - size - MENU_MARGIN))

/**
 * A popup menu at a point, moved to be inside the window. It takes the focus, and gives
 * it back when it closes: with Escape or Tab, a click elsewhere, or the window resized.
 */
export function Menu({
  at,
  label,
  onClose,
  children,
  role = 'menu',
}: {
  at: { x: number; y: number }
  label: string
  onClose: () => void
  children: ReactNode
  role?: 'menu' | 'dialog'
}) {
  const ref = useRef<HTMLDivElement>(null)
  const { x, y } = at
  // After every render, since what is in it (and so its height) can change.
  useLayoutEffect(() => {
    const menu = ref.current
    if (!menu) return
    menu.style.left = `${fit(x, menu.offsetWidth, window.innerWidth)}px`
    menu.style.top = `${fit(y, menu.offsetHeight, window.innerHeight)}px`
  })
  useEffect(() => {
    const menu = ref.current
    const opener = document.activeElement
    const first = menu?.querySelector<HTMLElement>('input, [role="menuitem"]:not(:disabled)')
    ;(first ?? menu)?.focus()
    return () => {
      // Unless something else (a dialog it opened, what was clicked) has taken it.
      const now = document.activeElement
      const free = !now || now === document.body || menu?.contains(now)
      if (free && opener instanceof HTMLElement && opener.isConnected) opener.focus({ preventScroll: true })
    }
  }, [])
  useEffect(() => {
    function away(e: MouseEvent) {
      if (ref.current && !ref.current.contains(e.target as Node)) onClose()
    }
    document.addEventListener('mousedown', away)
    window.addEventListener('resize', onClose)
    return () => {
      document.removeEventListener('mousedown', away)
      window.removeEventListener('resize', onClose)
    }
  }, [onClose])
  function onKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    if (e.key === 'Escape' || (e.key === 'Tab' && role === 'menu')) {
      e.preventDefault()
      e.stopPropagation()
      onClose()
      return
    }
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
    const items = Array.from(ref.current?.querySelectorAll<HTMLElement>('[role="menuitem"]:not(:disabled)') ?? [])
    if (items.length === 0) return
    e.preventDefault()
    const now = items.indexOf(document.activeElement as HTMLElement)
    const next = e.key === 'ArrowDown' ? (now + 1) % items.length : (Math.max(now, 0) - 1 + items.length) % items.length
    items[next].focus()
  }
  return createPortal(
    <div ref={ref} role={role} aria-label={label} className="pl-menu" tabIndex={-1} onKeyDown={onKeyDown}>
      {children}
    </div>,
    document.body,
  )
}

export function MenuItem({
  onSelect,
  children,
  disabled,
}: {
  onSelect: () => void
  children: ReactNode
  disabled?: boolean
}) {
  return (
    <button type="button" role="menuitem" className="pl-menu-item" disabled={disabled} onClick={onSelect}>
      {children}
    </button>
  )
}
