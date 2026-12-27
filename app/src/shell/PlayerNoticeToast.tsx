// What the player has to tell the user (a Song it skipped, an action that failed), as a
// toast. Plain words, a link to where it can be looked into, the raw error only under
// "Details". It also goes away when it no longer applies (see player.ts).
import type { Player } from '../player'
import { useRouter } from '../routes'
import { NoticeToast } from './NoticeToast'

export function PlayerNoticeToast({ player }: { player: Player }) {
  const { notice, dismissNotice } = player
  const { navigate } = useRouter()

  return (
    <NoticeToast id={notice?.id ?? null} label="Player notice" onDismiss={dismissNotice}>
      {notice && (
        <>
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
                {notice.link.to === 'song' ? 'Show the song' : 'Open the housekeeping crate'}
              </button>
            </>
          )}
          {notice.detail && (
            <details className="toast-details">
              <summary>Details</summary>
              <span className="small">{notice.detail}</span>
            </details>
          )}
        </>
      )}
    </NoticeToast>
  )
}
