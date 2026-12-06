// Recording-link suggestions (#119, docs/spec/housekeeping-crate.md): the two Songs side
// by side, each with the Album it is on, its length and (when the Titles are the same)
// its file name, and what Accept link and Reject link do, said where the user decides.
// The explanation follows what the code does: `recordings::link` / `unlink`, the Song
// page's Appears on and other copies, and Swap in for Missing Songs. The decisions and
// their toasts with Undo are in `decide.ts`.
import type { SongRow } from '../api'
import { formatDuration } from '../format'
import { songName } from '../player'
import { Link } from '../router'
import { CloudBadge } from '../views/SongTable'
import type { AlbumRef, Detail } from './api'
import { LINK_EXPLAINED, LINK_INTRO } from './linking'

/** The line under the kind's heading, and the "What does linking do?" disclosure. */
export function RecordingLinkHelp() {
  return (
    <div className="crate-link-help">
      <p className="small muted">{LINK_INTRO}</p>
      <details className="crate-link-explained">
        <summary className="small">What does linking do?</summary>
        <ul className="small">
          {LINK_EXPLAINED.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
      </details>
    </div>
  )
}

const fileName = (relPath: string) => relPath.split('/').pop() ?? relPath

/** One side of a suggestion: the Song, the Album it is on, its length. */
export function Side({
  id,
  song,
  album,
  showFile,
  caption,
}: {
  id: string
  song: SongRow | undefined
  album: AlbumRef | null
  showFile: boolean
  /** A word on what this side is ("Original"), if any. */
  caption?: string
}) {
  if (!song) return <div className="crate-link-side muted">A song no longer in the library</div>
  const length = formatDuration(song.durationMs)
  return (
    <div className="crate-link-side" aria-label={songName(song)} role="group">
      {caption && <span className="small muted crate-link-caption">{caption}</span>}
      <span className="crate-song">
        <Link to={{ view: 'song', id }} className="jump ell">
          {songName(song)}
        </Link>
        {song.artist && <span className="ell muted"> · {song.artist}</span>}
        {song.cloudOnly && <CloudBadge />}
      </span>
      <span className="small">
        {album ? (
          <>
            on{' '}
            <Link to={{ view: 'album', artist: album.albumArtist, title: album.title }} className="jump">
              {album.title}
            </Link>{' '}
            by{' '}
            <Link to={{ view: 'artist', name: album.albumArtist }} className="jump">
              {album.albumArtist}
            </Link>
          </>
        ) : (
          <span className="muted">on no album</span>
        )}
      </span>
      {length && <span className="small muted">{length}</span>}
      {showFile && <span className="small muted crate-entry ell">{fileName(song.relPath)}</span>}
    </div>
  )
}

/** A suggestion's two Songs, side by side. */
export function RecordingSuggestion({
  d,
  songs,
}: {
  d: Extract<Detail, { type: 'recordingSuggestion' }>
  songs: Map<string, SongRow>
}) {
  const [a, b] = [songs.get(d.song), songs.get(d.other)]
  // Same Titles: the file names tell them apart.
  const showFile = !!a && !!b && songName(a) === songName(b)
  return (
    <div className="crate-link-pair">
      <Side id={d.song} song={a} album={d.songAlbum} showFile={showFile} />
      <Side id={d.other} song={b} album={d.otherAlbum} showFile={showFile} />
    </div>
  )
}
