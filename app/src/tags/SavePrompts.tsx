// The tag editor's save prompts: before downloading cloud-only files, and when fields
// changed on disk meanwhile. Shown in the tag editor's dialog, or by `saveEdits` in the
// shared one.
import { useState } from 'react'
import { Prompt } from '../playlists/Overlays'
import * as tags from './api'
import type { Keep, Resolution, SongReport } from './api'
import { LABELS } from './edits'
import './tags.css'

/** "Download cloud-only files?": Back, Skip them, or Download and save. */
export function CloudPrompt({
  files,
  bytes,
  onAnswer,
}: {
  files: number
  bytes: number
  /** null: Back (nothing is saved). */
  onAnswer: (allowDownloads: boolean | null) => void
}) {
  return (
    <Prompt
      title="Download cloud-only files?"
      onCancel={() => onAnswer(null)}
      actions={
        <>
          <button type="button" className="button" onClick={() => onAnswer(null)}>
            Back
          </button>
          <button type="button" className="button" onClick={() => onAnswer(false)}>
            Skip them
          </button>
          <button type="button" className="button pl-primary" autoFocus onClick={() => onAnswer(true)}>
            Download and save
          </button>
        </>
      }
    >
      <p>{tags.filesAndSize(files, bytes)} will be downloaded and re-uploaded.</p>
    </Prompt>
  )
}

const key = (song: string, field: string) => `${song}\u001f${field}`

/** "Changed on disk": which value wins, per Song and field. Mine is chosen at first. */
export function ConflictsPrompt({
  reports,
  onAnswer,
}: {
  reports: SongReport[]
  /** null: Cancel (the conflicting fields stay as the files have them). */
  onAnswer: (resolutions: Resolution[] | null) => void
}) {
  const [choices, setChoices] = useState<Record<string, Keep>>(() => {
    const first: Record<string, Keep> = {}
    for (const r of reports) {
      if (r.result.kind === 'conflict') for (const c of r.result.conflicts) first[key(r.song, c.field)] = 'mine'
    }
    return first
  })
  const answer = () =>
    onAnswer(
      Object.entries(choices).map(([k, keep]) => {
        const [song, field] = k.split('\u001f')
        return { song, field, keep }
      }),
    )
  return (
    <Prompt
      title="Changed on disk"
      onCancel={() => onAnswer(null)}
      actions={
        <>
          <button type="button" className="button" onClick={() => onAnswer(null)}>
            Cancel
          </button>
          <button type="button" className="button pl-primary" onClick={answer}>
            Save
          </button>
        </>
      }
    >
      <p>These fields changed in the file since the editor showed them. Which value wins?</p>
      <ul className="te-conflicts">
        {reports.flatMap((r) =>
          r.result.kind === 'conflict'
            ? r.result.conflicts.map((c) => {
                const k = key(r.song, c.field)
                const choose = (keep: Keep) => setChoices((all) => ({ ...all, [k]: keep }))
                return (
                  <li key={k}>
                    <div className="te-conflict-head">
                      <strong>{LABELS[c.field] ?? c.field}</strong>
                      <span className="muted"> · {r.title ?? r.relPath}</span>
                    </div>
                    <label>
                      <input type="radio" checked={choices[k] === 'mine'} onChange={() => choose('mine')} />
                      Mine: {c.mine.join('; ') || '(empty)'}
                    </label>
                    <label>
                      <input type="radio" checked={choices[k] === 'theirs'} onChange={() => choose('theirs')} />
                      The file's: {c.onDisk.join('; ') || '(empty)'}
                    </label>
                  </li>
                )
              })
            : [],
        )}
      </ul>
    </Prompt>
  )
}
