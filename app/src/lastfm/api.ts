// Typed wrappers over Last.fm's commands in app/src-tauri/src/lastfm.rs
// (docs/spec/lastfm.md). No key, secret or session ever comes back from them.
import { invoke } from '@tauri-apps/api/core'

/** What Last.fm refuses, so that only the user can put it right. */
export type LastfmProblem = 'signIn' | 'apiKey' | 'secret' | 'suspended'

/** How far connecting an account has got. */
export type Connecting =
  | { stage: 'checking' }
  | { stage: 'allowing' }
  /** Access was allowed for another account: connecting it drops the waiting Plays. */
  | { stage: 'otherAccount'; account: string; waiting: number }

/** What Settings and the top bar show (the `lastfm-status` event). */
export type LastfmView = {
  hasKey: boolean
  account: string | null
  sendPlays: boolean
  showNowPlaying: boolean
  lastSentAt: number | null
  waiting: number
  problem: LastfmProblem | null
  /** Last.fm can't be reached: trying again later. Not a problem. */
  retrying: boolean
  connecting: Connecting | null
  /** Why the last attempt at connecting ended, if it failed. */
  connectError: string | null
}

export const lastfmStatus = () => invoke<LastfmView>('lastfm_status')
/** Opens Last.fm's page for creating an API key in the browser. */
export const openKeyPage = () => invoke<void>('lastfm_open_key_page')
/** Connects with this key and secret, or with the saved ones. How it goes is in the status. */
export const connectLastfm = (typed: { key: string; secret: string } | null) =>
  invoke<void>('lastfm_connect', { key: typed?.key ?? null, secret: typed?.secret ?? null })
export const cancelConnecting = () => invoke<void>('lastfm_cancel')
/** Connects the other account, dropping the Plays waiting for the first. */
export const confirmAccount = () => invoke<void>('lastfm_confirm_account')
export const setSendPlays = (on: boolean) => invoke<void>('lastfm_set_send_plays', { on })
export const setShowNowPlaying = (on: boolean) => invoke<void>('lastfm_set_show_now_playing', { on })
export const disconnectLastfm = () => invoke<void>('lastfm_disconnect')
export const removeKey = () => invoke<void>('lastfm_remove_key')
