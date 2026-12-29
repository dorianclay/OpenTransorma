// A notice floating over the page (never a bar that pushes it down), which goes away when
// dismissed or after NOTICE_MS.
import { useEffect } from 'react'
import type { ReactNode } from 'react'
import { Icon } from './Icon'

/** How long a notice stays up. */
export const NOTICE_MS = 12000

export function NoticeToast({
  id,
  label,
  onDismiss,
  children,
}: {
  /** Which notice is up, or null for none: each one starts the clock again. */
  id: string | number | null
  label: string
  onDismiss: () => void
  children: ReactNode
}) {
  useEffect(() => {
    if (id === null) return
    const timer = setTimeout(onDismiss, NOTICE_MS)
    return () => clearTimeout(timer)
  }, [id, onDismiss])

  return (
    // The live region stays in the page so screen readers announce what appears in it.
    <div className="toast-region" aria-live="assertive">
      {id !== null && (
        <div className="toast toast-notice" aria-label={label} role="group">
          <div className="toast-body">{children}</div>
          <button type="button" className="icon-button" aria-label="Dismiss" title="Dismiss" onClick={onDismiss}>
            <Icon name="close" size={14} />
          </button>
        </div>
      )}
    </div>
  )
}
