// "Look up online…" for row menus and Album pages, and the sentence Settings shows
// about what is sent.
import { useCallback } from 'react'
import { useRouter } from '../routes'
import { lookUpSongs } from './api'
import type { LookupStatus } from './api'

/** What is sent, and to whom: shown next to the switch. */
export const WHAT_IS_SENT =
  'When this is on, OpenTransorma sends the artist, album and title of songs with missing tags to MusicBrainz ' +
  '(and to Discogs, if you add a token below) and downloads the covers it finds from the Cover Art Archive or Discogs. ' +
  'Lengths are compared on this computer. No audio, file names or anything else about you or your files is sent. ' +
  'What it finds waits in the housekeeping crate as suggestions; no file changes until you accept one.'

/**
 * **Look up…** for some Songs: queues them (and their Albums) before anything else.
 * While lookup is off it opens Settings instead, where it can be turned on.
 */
export function useLookUp(): (songs: string[]) => void {
  const { navigate } = useRouter()
  return useCallback(
    (songs: string[]) => {
      if (songs.length === 0) return
      lookUpSongs(songs).then(
        (r) => {
          if (!r.enabled) navigate({ view: 'settings' })
        },
        () => {},
      )
    },
    [navigate],
  )
}

/** What lookup is doing, in a sentence (Settings, and the Crate's Suggested tags). */
export function activityText(status: LookupStatus): string {
  const progress = status.progress
  const due = progress && progress.due > 0 ? ` ${progress.due} songs still to check.` : ''
  switch (status.activity) {
    case 'off':
      return 'Off.'
    case 'idle':
      return progress ? `Up to date: ${progress.checked} songs checked.${due}` : 'Waiting for a library.'
    case 'working':
      return `Looking up…${due}`
    case 'waiting':
      return `Offline or a service is busy: trying again later.${due}`
  }
}
