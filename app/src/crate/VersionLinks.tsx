// Version-link suggestions (#129, docs/spec/housekeeping-crate.md): the version and its
// original side by side, each with the Album it is on, and what Accept link and Reject
// link do, said where the user decides (in the style of #119). The explanation follows
// what the code does: `versions::link` / `unlink`, and the Song page's Other versions.
import type { SongRow } from '../api'
import type { Detail } from './api'
import { VERSION_EXPLAINED, VERSION_INTRO } from './linking'
import { Side } from './RecordingLinks'

/** The line under the kind's heading, and the "What does a version link do?" disclosure. */
export function VersionLinkHelp() {
  return (
    <div className="crate-link-help">
      <p className="small muted">{VERSION_INTRO}</p>
      <details className="crate-link-explained">
        <summary className="small">What does a version link do?</summary>
        <ul className="small">
          {VERSION_EXPLAINED.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
      </details>
    </div>
  )
}

/** A suggestion's two Songs, the version first. */
export function VersionSuggestion({
  d,
  songs,
}: {
  d: Extract<Detail, { type: 'versionSuggestion' }>
  songs: Map<string, SongRow>
}) {
  return (
    <div className="crate-link-pair">
      <Side
        id={d.version}
        song={songs.get(d.version)}
        album={d.versionAlbum}
        showFile={false}
        caption={d.label ? `Version: ${d.label}` : 'Version'}
      />
      <Side id={d.original} song={songs.get(d.original)} album={d.originalAlbum} showFile={false} caption="Original" />
    </div>
  )
}
