// "Queue replaced · Undo": offered for a while after Play replaces the Queue
// (docs/spec/queue-and-playback.md, "The Queue").
import { useEffect } from 'react'
import type { Player } from '../player'
import { Icon } from './Icon'

/** How long the toast stays up. Undo itself lasts until the Queue is next edited. */
export const TOAST_MS = 8000

export function QueueToast({ player }: { player: Player }) {
  const { undoOffer, dismissUndo } = player

  // Each replacement starts the clock again.
  useEffect(() => {
    if (undoOffer === null) return
    const timer = setTimeout(dismissUndo, TOAST_MS)
    return () => clearTimeout(timer)
  }, [undoOffer, dismissUndo])

  // The live region stays in the page so screen readers announce what appears in it.
  return (
    <div className="toast-region" role="status">
      {undoOffer !== null && (
        <div className="toast">
          <span>Queue replaced</span>
          <span aria-hidden="true">·</span>
          <button type="button" className="toast-action" onClick={player.undo}>
            Undo
          </button>
          <button type="button" className="icon-button" aria-label="Dismiss" title="Dismiss" onClick={dismissUndo}>
            <Icon name="close" size={14} />
          </button>
        </div>
      )}
    </div>
  )
}
