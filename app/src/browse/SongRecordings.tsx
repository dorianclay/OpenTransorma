// A Song page's Recording sections (docs/spec/browse.md, Song): the other copies of its
// Recording, each with Unlink (#128), and its other versions (#129), each with its
// label and Album, with Unlink and "Link a version…". Every change's toast has Undo.
import { useEffect, useState } from 'react'
import type { SongRow } from '../api'
import { linkVersion, unlinkCopy, unlinkVersion } from '../crate/api'
import { linkToast, versionToast } from '../crate/decide'
import { FIND_DELAY_MS } from '../crate/kinds'
import { songName } from '../player'
import { Prompt } from '../playlists/Overlays'
import { openDialog, showToast, useReadOnly } from '../playlists/store'
import { Link } from '../router'
import { searchLibrary } from '../search/api'
import type { VersionRow } from './api'

const READ_ONLY = 'This Library is open read-only.'

const quoted = (song: SongRow) => `“${songName(song)}”`

/** "Other copies of this Recording", each with Unlink. Nothing when there are none. */
export function OtherCopies({ song, copies }: { song: string; copies: SongRow[] }) {
  const readOnly = useReadOnly()
  if (copies.length === 0) return null

  async function unlink(copy: SongRow) {
    try {
      const undo = await unlinkCopy(song, copy.id)
      linkToast(`Unlinked ${quoted(copy)}: it’s no longer a copy of this Recording`, undo)
    } catch (e) {
      showToast(`Couldn't unlink ${quoted(copy)}: ${e}`)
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

/** A first search for "Link a version…": the Title without trailing labels. */
function versionQuery(title: string): string {
  let q = title.trim()
  for (;;) {
    const next = q.replace(/\s*[([][^()[\]]*[)\]]$/, '').replace(/\s+[-–—]\s+[^-–—]*$/, '')
    if (next === q || !next.trim()) return q
    q = next
  }
}

/** "Other versions", each with its label, Album and Unlink, and "Link a version…". */
export function OtherVersions({ song, versions }: { song: SongRow; versions: VersionRow[] }) {
  const readOnly = useReadOnly()

  async function unlink(v: VersionRow) {
    try {
      const undo = await unlinkVersion(song.id, v.song.id)
      versionToast(`Unlinked ${quoted(v.song)}: it’s no longer listed as a version of this Song`, undo)
    } catch (e) {
      showToast(`Couldn't unlink ${quoted(v.song)}: ${e}`)
    }
  }

  function linkOne() {
    openDialog((close) => <LinkVersionDialog song={song} exclude={versions.map((v) => v.song.id)} close={close} />)
  }

  return (
    <section className="shelf" aria-label="Other versions">
      <div className="song-versions-head">
        <h2 className="shelf-title">Other versions</h2>
        <button
          type="button"
          className="button song-unlink"
          title={readOnly ? READ_ONLY : 'Link a remix, edit, live or other version of this Song'}
          disabled={readOnly}
          onClick={linkOne}
        >
          Link a version…
        </button>
      </div>
      {versions.length === 0 ? (
        <p className="small muted">No other versions linked. Remixes, edits and live takes linked to this Song show here.</p>
      ) : (
        <ul className="song-copies">
          {versions.map((v) => (
            <li key={v.song.id}>
              <Link to={{ view: 'song', id: v.song.id }}>{songName(v.song)}</Link>
              {v.label && <span className="badge song-version-label">{v.label}</span>}
              <span className="muted">
                {' · '}
                {v.album ? (
                  <>
                    on{' '}
                    <Link to={{ view: 'album', artist: v.album.albumArtist, title: v.album.title }}>{v.album.title}</Link>
                  </>
                ) : (
                  'on no Album'
                )}
              </span>{' '}
              {v.linked && (
                <button
                  type="button"
                  className="button song-unlink"
                  aria-label={`Unlink ${songName(v.song)}`}
                  title={readOnly ? READ_ONLY : 'Stop listing it as a version of this Song'}
                  disabled={readOnly}
                  onClick={() => void unlink(v)}
                >
                  Unlink
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}

/** **Link a version…**: search the Library for a Song to link as a version of `song`. */
function LinkVersionDialog({ song, exclude, close }: { song: SongRow; exclude: string[]; close: () => void }) {
  const [query, setQuery] = useState(() => versionQuery(songName(song)))
  const [found, setFound] = useState<SongRow[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    if (!query.trim()) return
    let live = true
    const timer = setTimeout(() => {
      searchLibrary(query, { songs: 20, artists: 0, albums: 0 }, true).then(
        (view) => {
          if (live && view) setFound(view.songs)
        },
        (e) => live && setError(String(e)),
      )
    }, FIND_DELAY_MS)
    return () => {
      live = false
      clearTimeout(timer)
    }
  }, [query])

  async function pick(other: SongRow) {
    setBusy(true)
    try {
      const undo = await linkVersion(song.id, other.id)
      close()
      versionToast(`Linked ${quoted(other)} as another version of ${quoted(song)}`, undo)
    } catch (e) {
      setError(String(e))
      setBusy(false)
    }
  }

  const skip = new Set([song.id, ...exclude])
  const shown = query.trim() ? found?.filter((s) => !skip.has(s.id)) : []
  return (
    <Prompt
      title={`Link a version of ${quoted(song)}`}
      onCancel={close}
      actions={
        <button type="button" className="button" onClick={close}>
          Cancel
        </button>
      }
    >
      <p className="small muted">
        Pick a remix, edit, live or other version of this Song. Both stay separate Recordings; each Song page lists the
        other under Other versions.
      </p>
      <label className="pl-field">
        Search the Library
        <input autoFocus value={query} onChange={(e) => setQuery(e.target.value)} onFocus={(e) => e.target.select()} />
      </label>
      <ul className="crate-find" aria-label="Songs found">
        {shown?.map((s) => (
          <li key={s.id}>
            <button type="button" className="crate-find-song" disabled={busy} onClick={() => void pick(s)}>
              <span className="ell">{songName(s)}</span>
              <span className="ell small muted">{[s.artist, s.relPath].filter(Boolean).join(' · ')}</span>
            </button>
          </li>
        ))}
        {shown?.length === 0 && query.trim() && <li className="muted small">No Songs found.</li>}
      </ul>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
    </Prompt>
  )
}
