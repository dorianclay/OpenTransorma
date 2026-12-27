// What the app says about Last.fm, in plain words (docs/spec/lastfm.md).
import type { LastfmProblem, LastfmView } from './api'

/** What is sent: shown in Settings, in the spec's words. */
export const WHAT_IS_SENT =
  'When Last.fm is connected, OpenTransorma sends it the artist, title, album, album artist, length and start time of ' +
  'the songs you play on this computer, and they appear on your Last.fm profile. No audio, file names or anything else ' +
  'about you or your files is sent. Your API key, secret and sign-in stay on this computer and are never saved in the ' +
  'library.'

/** What is wrong, and how to put it right. */
export const PROBLEMS: Record<LastfmProblem, { wrong: string; fix: string }> = {
  signIn: {
    wrong: 'Last.fm no longer accepts this sign-in.',
    fix: 'Connect again to go on sending plays.',
  },
  apiKey: {
    wrong: 'Last.fm refused the API key.',
    fix: 'Enter the key and secret again, or use another key.',
  },
  secret: {
    wrong: 'Last.fm refused the shared secret.',
    fix: 'Enter the key and its secret again.',
  },
  suspended: {
    wrong: 'Last.fm has suspended this API key.',
    fix: 'Write to Last.fm about it, then connect again, or use another key.',
  },
}

export const plays = (n: number) => `${n} ${n === 1 ? 'play' : 'plays'}`

const MINUTE = 60_000
const inWords = new Intl.RelativeTimeFormat('en', { numeric: 'always' })

/** "5 minutes ago". A clock set back counts as just now. */
export function ago(then: number, now: number): string {
  const minutes = Math.floor((now - then) / MINUTE)
  if (minutes < 1) return 'just now'
  if (minutes < 60) return inWords.format(-minutes, 'minute')
  if (minutes < 24 * 60) return inWords.format(-Math.floor(minutes / 60), 'hour')
  return inWords.format(-Math.floor(minutes / (24 * 60)), 'day')
}

/** "Connected as someone. Last play sent 5 minutes ago. 3 waiting." */
export function statusText(view: LastfmView, now: number): string {
  const said = [view.problem ? `Last.fm account: ${view.account}.` : `Connected as ${view.account}.`]
  said.push(view.lastSentAt === null ? 'No plays sent yet.' : `Last play sent ${ago(view.lastSentAt, now)}.`)
  if (view.waiting > 0) said.push(`${view.waiting} waiting.`)
  if (view.retrying && !view.problem) said.push("Last.fm can't be reached right now: trying again later.")
  return said.join(' ')
}
