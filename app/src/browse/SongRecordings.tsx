// A Song page's Recording sections (docs/spec/browse.md, Song): the other copies of its
// Recording, each with Unlink (#128), whose toast has Undo.
import type { SongRow } from '../api'
import { unlinkCopy } from '../crate/api'
import { linkToast } from '../crate/decide'
import { songName } from '../player'
import { showToast, useReadOnly } from '../playlists/store'
import { Link } from '../router'

const READ_ONLY = 'This Library is open read-only.'

/** "Other copies of this Recording", each with Unlink. Nothing when there are none. */
export function OtherCopies({ song, copies }: { song: string; copies: SongRow[] }) {
  const readOnly = useReadOnly()
  if (copies.length === 0) return null

  async function unlink(copy: SongRow) {
    try {
      const undo = await unlinkCopy(song, copy.id)
      linkToast(`Unlinked “${songName(copy)}”: it’s no longer a copy of this Recording`, undo)
    } catch (e) {
      showToast(`Couldn't unlink “${songName(copy)}”: ${e}`)
    }
  }

  return (
    <section className="shelf" aria-label="Other copies">
      <h2 className="shelf-title">Other copies of this Recording</h2>
      <ul className="song-copies">
        {copies.map((c) => (
          <li key={c.id}>
            <Link to={{ view: 'song', id: c.id }}>{songName(c)}</Link>
            <span className="muted"> · {c.relPath}</span>{' '}
            <button
              type="button"
              className="button song-unlink"
              aria-label={`Unlink ${songName(c)}`}
              title={readOnly ? READ_ONLY : 'Mark it as a different Recording'}
              disabled={readOnly}
              onClick={() => void unlink(c)}
            >
              Unlink
            </button>
          </li>
        ))}
      </ul>
    </section>
  )
}
