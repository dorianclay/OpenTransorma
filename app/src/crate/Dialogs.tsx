// The Crate's dialogs: a yes/no question, Find… for a playlist entry that matched no
// Song, and the tag-gap checklist. Shown with the shared overlay (../playlists/store).
import { useEffect, useState } from 'react'
import type { SongRow } from '../api'
import { Prompt } from '../playlists/Overlays'
import { songName } from '../player'
import { searchLibrary } from '../search/api'
import { CHECKLIST_FIELDS, FIND_DELAY_MS, fieldName, guessQuery } from './kinds'

/** A yes/no question; `onAnswer(true)` for `action`. */
export function ConfirmDialog({
  title,
  message,
  action,
  onAnswer,
}: {
  title: string
  message: string
  action: string
  onAnswer: (yes: boolean) => void
}) {
  return (
    <Prompt
      title={title}
      onCancel={() => onAnswer(false)}
      actions={
        <>
          <button type="button" className="button" onClick={() => onAnswer(false)}>
            Cancel
          </button>
          <button type="button" className="button pl-primary" autoFocus onClick={() => onAnswer(true)}>
            {action}
          </button>
        </>
      }
    >
      <p>{message}</p>
    </Prompt>
  )
}

/** Asks for an optional note: Add to Housekeeping Crate…, Edit note…. */
export function NoteDialog({
  title,
  action,
  initial = '',
  onSubmit,
  close,
}: {
  title: string
  action: string
  initial?: string
  onSubmit: (note: string) => Promise<void>
  close: () => void
}) {
  const [note, setNote] = useState(initial)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  async function submit() {
    if (busy) return
    setBusy(true)
    try {
      await onSubmit(note.trim())
      close()
    } catch (e) {
      setError(String(e))
      setBusy(false)
    }
  }
  return (
    <Prompt
      title={title}
      onCancel={close}
      onSubmit={() => void submit()}
      actions={
        <>
          <button type="button" className="button" onClick={close}>
            Cancel
          </button>
          <button type="submit" className="button pl-primary" disabled={busy}>
            {action}
          </button>
        </>
      }
    >
      <label className="pl-field">
        Note (optional)
        <input
          autoFocus
          value={note}
          placeholder="What to address, e.g. wrong year"
          onChange={(e) => setNote(e.target.value)}
        />
      </label>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
    </Prompt>
  )
}

/** **Find…**: search the Library for the Song an unmatched entry meant. */
export function FindDialog({
  entry,
  playlistName,
  onPick,
  close,
}: {
  entry: string
  playlistName: string
  onPick: (song: SongRow) => Promise<void>
  close: () => void
}) {
  const [query, setQuery] = useState(() => guessQuery(entry))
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
  async function pick(song: SongRow) {
    setBusy(true)
    try {
      await onPick(song)
      close()
    } catch (e) {
      setError(String(e))
      setBusy(false)
    }
  }
  const shown = query.trim() ? found : []
  return (
    <Prompt
      title={`Find the Song for this entry`}
      onCancel={close}
      actions={
        <button type="button" className="button" onClick={close}>
          Cancel
        </button>
      }
    >
      <p className="small muted">
        In {playlistName}: <code className="crate-entry">{entry}</code>
      </p>
      <label className="pl-field">
        Search the Library
        <input autoFocus value={query} onChange={(e) => setQuery(e.target.value)} onFocus={(e) => e.target.select()} />
      </label>
      <ul className="crate-find" aria-label="Songs found">
        {shown?.map((song) => (
          <li key={song.id}>
            <button type="button" className="crate-find-song" disabled={busy} onClick={() => void pick(song)}>
              <span className="ell">{songName(song)}</span>
              <span className="ell small muted">
                {[song.artist, song.relPath].filter(Boolean).join(' · ')}
              </span>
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

/** The tag-gap checklist: which empty fields count as gaps in this Library. */
export function ChecklistDialog({
  initial,
  onSave,
  close,
}: {
  initial: string[]
  onSave: (fields: string[]) => Promise<void>
  close: () => void
}) {
  const [ticked, setTicked] = useState<string[]>(initial)
  const [other, setOther] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const offered = [...CHECKLIST_FIELDS, ...initial.filter((f) => !CHECKLIST_FIELDS.includes(f))]
  const [extra, setExtra] = useState<string[]>([])
  const all = [...offered, ...extra.filter((f) => !offered.includes(f))]
  const toggle = (field: string) =>
    setTicked((t) => (t.includes(field) ? t.filter((f) => f !== field) : [...t, field]))
  function addOther() {
    const field = other.trim().toUpperCase()
    if (!field) return
    if (!all.includes(field)) setExtra((e) => [...e, field])
    if (!ticked.includes(field)) setTicked((t) => [...t, field])
    setOther('')
  }
  async function save() {
    setBusy(true)
    try {
      await onSave(all.filter((f) => ticked.includes(f)))
      close()
    } catch (e) {
      setError(String(e))
      setBusy(false)
    }
  }
  return (
    <Prompt
      title="Tag gap checklist"
      onCancel={close}
      actions={
        <>
          <button type="button" className="button" onClick={close}>
            Cancel
          </button>
          <button type="button" className="button pl-primary" disabled={busy} onClick={() => void save()}>
            Save
          </button>
        </>
      }
    >
      <p className="small muted">A Song shows under Empty fields when it leaves a ticked field empty.</p>
      <fieldset className="crate-checklist">
        <legend className="crate-visually-hidden">Fields</legend>
        {all.map((field) => (
          <label key={field}>
            <input type="checkbox" checked={ticked.includes(field)} onChange={() => toggle(field)} />
            {fieldName(field)}
            {field === 'TITLE' && <span className="small muted"> (only a file name)</span>}
            {field === 'COVER' && <span className="small muted"> (not detected yet)</span>}
          </label>
        ))}
      </fieldset>
      <div className="crate-other">
        <input
          aria-label="Another field"
          placeholder="Another field, e.g. MOOD"
          value={other}
          onChange={(e) => setOther(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') {
              e.preventDefault()
              addOther()
            }
          }}
        />
        <button type="button" className="button" disabled={!other.trim()} onClick={addOther}>
          Add
        </button>
      </div>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
    </Prompt>
  )
}
