// Says when Last.fm refuses the sign-in or key: once when it happens, and once each time
// the app starts until it is fixed. The badge on the Settings button stays meanwhile.
import { useCallback, useState } from 'react'
import { useRouter } from '../routes'
import { NoticeToast } from '../shell/NoticeToast'
import { useLastfm } from './store'
import { PROBLEMS } from './text'

export function LastfmToast() {
  const view = useLastfm()
  const { navigate } = useRouter()
  const problem = view?.problem ?? null
  const [dismissed, setDismissed] = useState(false)
  // Fixed: the next problem is news again. (One turning into another isn't.)
  if (view && !problem && dismissed) setDismissed(false)
  const dismiss = useCallback(() => setDismissed(true), [])

  return (
    <NoticeToast id={problem && !dismissed ? 'problem' : null} label="Last.fm notice" onDismiss={dismiss}>
      {problem && (
        <>
          <span>{PROBLEMS[problem].wrong} Until this is fixed, plays wait.</span>{' '}
          <button
            type="button"
            className="toast-action"
            onClick={() => {
              navigate({ view: 'settings' })
              dismiss()
            }}
          >
            Open settings
          </button>
        </>
      )}
    </NoticeToast>
  )
}
