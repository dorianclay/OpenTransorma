// What the player has to tell the user (a Song it skipped, an action that failed), as a
// toast over the page, never a bar that pushes the page down. Plain words, a link to
// where it can be looked into, the raw error only under "Details". It goes away when
// dismissed, after NOTICE_MS, or when it no longer applies (see player.ts).
import { useEffect } from 'react'
import type { Player } from '../player'
import { useRouter } from '../routes'
import { Icon } from './Icon'

/** How long a notice stays up. */
export const NOTICE_MS = 12000

export function PlayerNoticeToast({ player }: { player: Player }) {
  const { notice, dismissNotice } = player
  const { navigate } = useRouter()

  // Each notice starts the clock again.
  const id = notice?.id
  useEffect(() => {
    if (id === undefined) return
    const timer = setTimeout(dismissNotice, NOTICE_MS)
    return () => clearTimeout(timer)
  }, [id, dismissNotice])

  return (
    // The live region stays in the page so screen readers announce what appears in it.
    <div className="toast-region" aria-live="assertive">
      {notice && (
        <div className="toast toast-notice" aria-label="Player notice" role="group">
          <div className="toast-body">
            <span>{notice.text}</span>
            {notice.link && (
              <>
                {' '}
                <button
                  type="button"
                  className="toast-action"
                  onClick={() => {
                    const link = notice.link!
                    navigate(link.to === 'song' ? { view: 'song', id: link.id } : { view: 'crate' })
                    dismissNotice()
                  }}
                >
                  {notice.link.to === 'song' ? 'Show the Song' : 'Open the Housekeeping Crate'}
                </button>
              </>
            )}
            {notice.detail && (
              <details className="toast-details">
                <summary>Details</summary>
                <span className="small">{notice.detail}</span>
              </details>
            )}
          </div>
          <button type="button" className="icon-button" aria-label="Dismiss" title="Dismiss" onClick={dismissNotice}>
            <Icon name="close" size={14} />
          </button>
        </div>
      )}
    </div>
  )
}
