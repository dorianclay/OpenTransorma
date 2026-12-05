// The tag editor (docs/spec/tag-editing.md): one Song, a selection, or an Album's
// shared fields. Fields that differ across the selection show ‹keep› and are left
// alone unless typed over; multi-value fields are chips. Saving writes file by file,
// asks before downloading cloud-only files, asks which value wins where a file changed
// on disk meanwhile, and ends with a summary (with Undo) in the toast.
import { useCallback, useEffect, useId, useRef, useState } from 'react'
import type { KeyboardEvent, ReactNode } from 'react'
import { open } from '@tauri-apps/plugin-dialog'
import { forgetArtwork, useArtwork } from '../browse/artwork'
import { Prompt } from '../playlists/Overlays'
import { showToast } from '../playlists/store'
import * as tags from './api'
import { CompletingInput } from './Completions'
import { COVER_EXTENSIONS, COVER_TYPES, pastedCover } from './paste'
import type { CoverInput, EditorField, EditorView, Keep, SaveSummary, SongReport } from './api'
import { ALBUM_FIELDS, LABELS, NO_EDITS, changesFor, fieldName, shownValues, withValue, withoutValue } from './edits'
import type { Edits, FieldEdit } from './edits'
import './tags.css'

const IMAGES = [{ name: 'Images', extensions: COVER_EXTENSIONS }]

type Phase =
  | { step: 'edit' }
  | { step: 'cloud' }
  | { step: 'saving'; done: number; total: number }
  | { step: 'conflicts'; reports: SongReport[]; choices: Record<string, Keep>; so_far: SaveSummary; allowDownloads: boolean }

const key = (song: string, field: string) => `${song}\u001f${field}`

/** Adds the counts of a follow-up save (after conflicts were answered) to a summary. */
function merge(a: SaveSummary, b: SaveSummary): SaveSummary {
  return {
    saved: a.saved + b.saved,
    unchanged: a.unchanged + b.unchanged,
    skipped: [...a.skipped, ...b.skipped],
    conflicts: b.conflicts,
    failed: [...a.failed, ...b.failed],
  }
}

/** Puts the last edit back; the result goes to the toast. */
async function undoLastEdit() {
  try {
    showToast(`Undone · ${tags.summaryText(await tags.undo())}`)
  } catch (e) {
    showToast(`Couldn't undo: ${e}`)
  }
}

export function TagEditor({ songs, album = false, close }: { songs: string[]; album?: boolean; close: () => void }) {
  const [view, setView] = useState<EditorView | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [edits, setEdits] = useState<Edits>(NO_EDITS)
  const [cover, setCover] = useState<CoverInput | null>(null)
  const [phase, setPhase] = useState<Phase>({ step: 'edit' })

  const load = useCallback(() => {
    tags.editorView(songs).then(setView, (e) => setError(String(e)))
  }, [songs])
  useEffect(load, [load])

  // Pasting an image anywhere in the editor (but text into a text field) sets the cover.
  const editing = useRef(false)
  useEffect(() => {
    editing.current = phase.step === 'edit' && view !== null
  })
  useEffect(() => {
    const onPaste = (e: ClipboardEvent) => {
      if (!editing.current) return
      const pasted = pastedCover(e.clipboardData, e.target)
      if (!pasted) return
      e.preventDefault()
      void pasted.then((p) => {
        if ('cover' in p) {
          setCover(p.cover)
          setError(null)
        } else setError(p.problem)
      })
    }
    document.addEventListener('paste', onPaste)
    return () => document.removeEventListener('paste', onPaste)
  }, [])

  const one = view?.songs.length === 1 ? view.songs[0] : null
  const title = album ? 'Edit album' : one ? 'Edit tags' : `Edit tags · ${songs.length} Songs`

  function setField(field: string, edit: FieldEdit | null) {
    setEdits((e) => {
      const fields = { ...e.fields }
      if (edit) fields[field] = edit
      else delete fields[field]
      return { ...e, fields }
    })
  }

  async function save(allowDownloads: boolean, resolutions: tags.Resolution[] = [], only?: string[]) {
    if (!view) return
    const changes = changesFor(view, edits)
    setPhase({ step: 'saving', done: 0, total: (only ?? songs).length })
    const stop = tags.onSaveProgress((p) => setPhase({ step: 'saving', ...p }))
    try {
      const summary = await tags.save({ songs: only ?? songs, changes, allowDownloads, resolutions }, cover, !!only)
      if (cover) forgetArtwork(only ?? songs)
      return summary
    } catch (e) {
      setError(String(e))
      setPhase({ step: 'edit' })
      return null
    } finally {
      stop()
    }
  }

  function finish(summary: SaveSummary, allowDownloads: boolean) {
    if (summary.conflicts.length > 0) {
      const choices: Record<string, Keep> = {}
      for (const r of summary.conflicts) {
        if (r.result.kind === 'conflict') for (const c of r.result.conflicts) choices[key(r.song, c.field)] = 'mine'
      }
      setPhase({ step: 'conflicts', reports: summary.conflicts, choices, so_far: summary, allowDownloads })
      return
    }
    close()
    showToast(tags.summaryText(summary), summary.saved > 0 ? undoLastEdit : undefined)
  }

  async function start(allowDownloads: boolean) {
    const summary = await save(allowDownloads)
    if (summary) finish(summary, allowDownloads)
  }

  function onSave() {
    if (!view) return
    if (changesFor(view, edits).length === 0 && !cover) {
      close()
      return
    }
    if (view.cloudOnly > 0) setPhase({ step: 'cloud' })
    else void start(false)
  }

  async function answerConflicts(p: Extract<Phase, { step: 'conflicts' }>) {
    const resolutions = Object.entries(p.choices).map(([k, keep]) => {
      const [song, field] = k.split('\u001f')
      return { song, field, keep }
    })
    const summary = await save(
      p.allowDownloads,
      resolutions,
      p.reports.map((r) => r.song),
    )
    if (summary) finish(merge(p.so_far, summary), p.allowDownloads)
  }

  if (phase.step === 'cloud' && view) {
    return (
      <Prompt
        title="Download cloud-only files?"
        onCancel={() => setPhase({ step: 'edit' })}
        actions={
          <>
            <button type="button" className="button" onClick={() => setPhase({ step: 'edit' })}>
              Back
            </button>
            <button type="button" className="button" onClick={() => void start(false)}>
              Skip them
            </button>
            <button type="button" className="button pl-primary" autoFocus onClick={() => void start(true)}>
              Download and save
            </button>
          </>
        }
      >
        <p>{tags.filesAndSize(view.cloudOnly, view.cloudOnlyBytes)} will be downloaded and re-uploaded.</p>
      </Prompt>
    )
  }

  if (phase.step === 'conflicts') {
    return (
      <Prompt
        title="Changed on disk"
        onCancel={() => {
          close()
          showToast(tags.summaryText(phase.so_far))
        }}
        actions={
          <>
            <button
              type="button"
              className="button"
              onClick={() => {
                close()
                showToast(tags.summaryText(phase.so_far))
              }}
            >
              Cancel
            </button>
            <button type="button" className="button pl-primary" onClick={() => void answerConflicts(phase)}>
              Save
            </button>
          </>
        }
      >
        <p>These fields changed in the file since the editor showed them. Which value wins?</p>
        <ul className="te-conflicts">
          {phase.reports.flatMap((r) =>
            r.result.kind === 'conflict'
              ? r.result.conflicts.map((c) => {
                  const k = key(r.song, c.field)
                  const choose = (keep: Keep) => setPhase({ ...phase, choices: { ...phase.choices, [k]: keep } })
                  return (
                    <li key={k}>
                      <div className="te-conflict-head">
                        <strong>{LABELS[c.field] ?? c.field}</strong>
                        <span className="muted"> · {r.title ?? r.relPath}</span>
                      </div>
                      <label>
                        <input type="radio" checked={phase.choices[k] === 'mine'} onChange={() => choose('mine')} />
                        Mine: {c.mine.join('; ') || '(empty)'}
                      </label>
                      <label>
                        <input type="radio" checked={phase.choices[k] === 'theirs'} onChange={() => choose('theirs')} />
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

  const saving = phase.step === 'saving'
  return (
    <Prompt
      title={title}
      onCancel={() => !saving && close()}
      onSubmit={onSave}
      actions={
        <>
          {saving && (
            <span className="muted te-progress" role="status">
              Saving {phase.done} of {phase.total}…
            </span>
          )}
          <button type="button" className="button" onClick={close} disabled={saving}>
            Cancel
          </button>
          <button type="submit" className="button pl-primary" disabled={!view || saving}>
            Save
          </button>
        </>
      }
    >
      <div className="te-body">
        {error && (
          <p role="alert" className="error">
            {error}
          </p>
        )}
        {!view ? (
          !error && <p className="muted">Loading…</p>
        ) : (
          <Fields
            view={view}
            album={album}
            edits={edits}
            setEdits={setEdits}
            setField={setField}
            reload={load}
            onError={setError}
          />
        )}
        {view && <CoverField one={one?.id ?? null} cover={cover} setCover={setCover} />}
        {view && view.songs.some((s) => s.blocked) && (
          <p className="muted small">
            {view.songs.filter((s) => s.blocked).length} of these Songs can't be written:{' '}
            {[...new Set(view.songs.flatMap((s) => s.blocked ?? []))].join('; ')}.
          </p>
        )}
      </div>
    </Prompt>
  )
}

function Fields({
  view,
  album,
  edits,
  setEdits,
  setField,
  reload,
  onError,
}: {
  view: EditorView
  album: boolean
  edits: Edits
  setEdits: (f: (e: Edits) => Edits) => void
  setField: (field: string, edit: FieldEdit | null) => void
  reload: () => void
  onError: (e: string) => void
}) {
  const one = view.songs.length === 1 ? view.songs[0].id : null
  const byName = new Map(view.fields.map((f) => [f.field, f]))
  const renamed = new Map(edits.renames.map((r) => [r.from, r.to]))
  const common = album
    ? ALBUM_FIELDS.flatMap((f) => byName.get(f) ?? [])
    : view.fields.filter((f) => f.common)
  const extended = album ? [] : view.fields.filter((f) => !f.common)
  // Fields added in this edit.
  const added = Object.keys(edits.fields).filter(
    (f) => !byName.has(f) && ![...renamed.values()].includes(f),
  )

  const row = (info: EditorField, name = info.field) => (
    <FieldRow
      key={info.field}
      name={name}
      info={info}
      edit={edits.fields[name]}
      onChange={(e) => setField(name, e)}
      separators={one ? view.separators.find((s) => s.field === info.field) : undefined}
      song={one}
      reload={reload}
      onError={onError}
      onRename={
        info.common || !byName.has(info.field)
          ? undefined
          : (to) =>
              setEdits((e) => ({
                ...e,
                renames: [...e.renames.filter((r) => r.from !== info.field), { from: info.field, to }],
              }))
      }
    />
  )

  return (
    <>
      <div className="te-grid">{common.map((f) => row(f))}</div>
      {!album && (
        <section aria-label="Extended fields" className="te-extended">
          <h3>Extended fields</h3>
          <div className="te-grid">
            {extended.map((f) => row(f, renamed.get(f.field) ?? f.field))}
            {added.map((name) =>
              row({ field: name, common: false, multi: false, values: [], raw: [], allValues: [], completes: false }),
            )}
          </div>
          <AddField onAdd={(name, value) => setField(name, { kind: 'set', values: [value] })} />
        </section>
      )}
    </>
  )
}

function FieldRow({
  name,
  info,
  edit,
  onChange,
  separators,
  song,
  reload,
  onError,
  onRename,
}: {
  name: string
  info: EditorField
  edit: FieldEdit | undefined
  onChange: (e: FieldEdit | null) => void
  separators?: tags.FieldSeparators
  song: string | null
  reload: () => void
  onError: (e: string) => void
  onRename?: (to: string) => void
}) {
  const id = useId()
  const label = LABELS[name] ?? name
  let control: ReactNode
  if (info.multi) {
    control = <ChipsField id={id} label={label} info={info} edit={edit} onChange={onChange} />
  } else if (info.field === 'COMPILATION') {
    const value = edit?.kind === 'set' ? (edit.values.length ? 'yes' : 'no') : info.values ? (info.values.length ? 'yes' : 'no') : 'keep'
    control = (
      <select
        id={id}
        value={value}
        onChange={(e) =>
          onChange(e.target.value === 'keep' ? null : { kind: 'set', values: e.target.value === 'yes' ? ['1'] : [] })
        }
      >
        {info.values === null && <option value="keep">‹keep›</option>}
        <option value="yes">Yes</option>
        <option value="no">No</option>
      </select>
    )
  } else {
    const shown = shownValues(info, edit)
    const setText = (text: string) =>
      // Emptying a ‹keep› field leaves it alone again.
      onChange(info.values === null && !text ? null : { kind: 'set', values: text ? [text] : [] })
    control = (
      <CompletingInput
        id={id}
        field={info.completes ? info.field : null}
        value={shown?.join('; ') ?? ''}
        placeholder={shown === null ? '‹keep›' : ''}
        onChange={setText}
        onAccept={setText}
      />
    )
  }
  return (
    <>
      <label htmlFor={id} className="te-label">
        {label}
      </label>
      <div className="te-control">
        {control}
        {onRename && <FieldActions name={name} onRename={onRename} onRemove={() => onChange({ kind: 'set', values: [] })} />}
        {song && separators && (
          <SplitFixes field={info.field} raw={info.raw ?? []} separators={separators} song={song} reload={reload} onError={onError} />
        )}
      </div>
    </>
  )
}

/** Chips: edit the list when every Song agrees; else add to / remove from all. */
function ChipsField({
  id,
  label,
  info,
  edit,
  onChange,
}: {
  id: string
  label: string
  info: EditorField
  edit: FieldEdit | undefined
  onChange: (e: FieldEdit | null) => void
}) {
  const [text, setText] = useState('')
  const mixed = info.values === null
  const delta = edit?.kind === 'delta' ? edit : { kind: 'delta' as const, add: [], remove: [] }
  const chips = mixed
    ? [...info.allValues.filter((v) => !delta.remove.includes(v)), ...delta.add]
    : (shownValues(info, edit) ?? [])

  function remove(value: string) {
    if (!mixed) onChange({ kind: 'set', values: withoutValue(chips, value) })
    else if (delta.add.includes(value)) onChange({ ...delta, add: delta.add.filter((v) => v !== value) })
    else onChange({ ...delta, remove: [...delta.remove, value] })
  }
  function add(taken?: string) {
    const value = (taken ?? text).trim()
    setText('')
    if (!value) return
    if (!mixed) onChange({ kind: 'set', values: withValue(chips, value) })
    else onChange({ ...delta, add: withValue(delta.add, value), remove: withoutValue(delta.remove, value) })
  }
  function onKeyDown(e: KeyboardEvent<HTMLInputElement>) {
    if (e.key === 'Enter') {
      e.preventDefault()
      add()
    }
  }

  return (
    <div className="te-chips">
      {mixed && <span className="te-keep muted">‹keep›</span>}
      {chips.map((v) => (
        <span key={v} className="te-chip">
          {v}
          <button
            type="button"
            className="te-chip-x"
            aria-label={mixed ? `Remove ${v} from all` : `Remove ${v}`}
            onClick={() => remove(v)}
          >
            ×
          </button>
        </span>
      ))}
      <CompletingInput
        id={id}
        field={info.completes ? info.field : null}
        className="te-chip-input"
        value={text}
        aria-label={mixed ? `Add a value to every Song's ${label}` : `Add a value to ${label}`}
        placeholder={mixed ? 'Add to all…' : 'Add…'}
        onChange={setText}
        onAccept={add}
        exclude={chips}
        onKeyDown={onKeyDown}
        onBlur={() => add()}
      />
    </div>
  )
}

/** Rename or remove a custom field. */
function FieldActions({ name, onRename, onRemove }: { name: string; onRename: (to: string) => void; onRemove: () => void }) {
  const [renaming, setRenaming] = useState<string | null>(null)
  if (renaming !== null) {
    return (
      <span className="te-inline">
        <input aria-label={`New name for ${name}`} value={renaming} autoFocus onChange={(e) => setRenaming(fieldName(e.target.value))} />
        <button
          type="button"
          className="button"
          disabled={!renaming}
          onClick={() => {
            onRename(renaming)
            setRenaming(null)
          }}
        >
          Rename
        </button>
      </span>
    )
  }
  return (
    <span className="te-inline">
      <button type="button" className="button te-small" onClick={() => setRenaming(name)}>
        Rename…
      </button>
      <button type="button" className="button te-small" onClick={onRemove}>
        Remove
      </button>
    </span>
  )
}

/** Add a custom text field. */
function AddField({ onAdd }: { onAdd: (name: string, value: string) => void }) {
  const [name, setName] = useState('')
  const [value, setValue] = useState('')
  return (
    <div className="te-inline te-add-field">
      <input aria-label="New field name" placeholder="FIELD" value={name} onChange={(e) => setName(fieldName(e.target.value))} />
      <input aria-label="New field value" placeholder="Value" value={value} onChange={(e) => setValue(e.target.value)} />
      <button
        type="button"
        className="button"
        disabled={!name || !value.trim()}
        onClick={() => {
          onAdd(name, value)
          setName('')
          setValue('')
        }}
      >
        Add field
      </button>
    </div>
  )
}

/** One Song's fixes for how a field is split: Never split this value, Separator for this Song…. */
function SplitFixes({
  field,
  raw,
  separators,
  song,
  reload,
  onError,
}: {
  field: string
  raw: string[]
  separators: tags.FieldSeparators
  song: string
  reload: () => void
  onError: (e: string) => void
}) {
  const [form, setForm] = useState<'never' | 'separator' | null>(null)
  const [value, setValue] = useState('')
  const own = separators.song ?? separators.library
  const [lines, setLines] = useState(own.join('\n'))
  const label = LABELS[field] ?? field

  async function run(action: () => Promise<unknown>) {
    try {
      await action()
      setForm(null)
      reload()
    } catch (e) {
      onError(String(e))
    }
  }

  if (form === 'never') {
    return (
      <span className="te-inline">
        <input aria-label={`Value of ${label} never to split`} value={value} autoFocus onChange={(e) => setValue(e.target.value)} />
        <button type="button" className="button" disabled={!value.trim()} onClick={() => run(() => tags.neverSplit(field, value.trim()))}>
          Never split
        </button>
        <button type="button" className="button te-small" onClick={() => setForm(null)}>
          Cancel
        </button>
      </span>
    )
  }
  if (form === 'separator') {
    return (
      <span className="te-inline te-separators">
        <textarea
          aria-label={`Separators of ${label} for this Song, one per line`}
          value={lines}
          rows={Math.max(2, own.length)}
          onChange={(e) => setLines(e.target.value)}
        />
        <button
          type="button"
          className="button"
          onClick={() => run(() => tags.setSongSeparators(song, field, lines.split('\n').filter((l) => l !== '')))}
        >
          Use for this Song
        </button>
        {separators.song && (
          <button type="button" className="button te-small" onClick={() => run(() => tags.setSongSeparators(song, field, null))}>
            Use the Library's
          </button>
        )}
        <button type="button" className="button te-small" onClick={() => setForm(null)}>
          Cancel
        </button>
      </span>
    )
  }
  return (
    <span className="te-inline">
      <button
        type="button"
        className="button te-small"
        onClick={() => {
          setValue(raw[0] ?? '')
          setForm('never')
        }}
      >
        Never split…
      </button>
      <button type="button" className="button te-small" onClick={() => setForm('separator')}>
        Separator for this Song…
      </button>
    </span>
  )
}

/** Replace or remove the embedded front cover. Other pictures are kept. */
function CoverField({
  one,
  cover,
  setCover,
}: {
  one: string | null
  cover: CoverInput | null
  setCover: (c: CoverInput | null) => void
}) {
  const current = useArtwork(one)
  async function choose() {
    const path = await open({ multiple: false, directory: false, title: 'Choose a front cover', filters: IMAGES })
    if (typeof path === 'string') setCover({ op: 'replace', path })
  }
  return (
    <section aria-label="Cover art" className="te-cover">
      <h3>Front cover</h3>
      <p className="muted small">Choose an image file, or paste an image or a copied image file.</p>
      <div className="te-inline">
        {one && current && !cover && <img className="te-cover-art" src={current} alt="Current front cover" />}
        {cover?.op === 'pasted' && (
          <img className="te-cover-art" src={`data:${cover.type};base64,${cover.data}`} alt="New front cover" />
        )}
        <span className="muted">
          {cover?.op === 'replace'
            ? `New: ${cover.path.split(/[\\/]/).pop()}`
            : cover?.op === 'pasted'
              ? `New: pasted ${COVER_TYPES[cover.type] ?? 'image'} (${Math.max(1, Math.round(cover.size / 1024))} KB)`
              : cover?.op === 'remove'
              ? 'Will be removed'
              : 'Unchanged'}
        </span>
        <button type="button" className="button te-small" onClick={() => void choose()}>
          Replace…
        </button>
        <button type="button" className="button te-small" onClick={() => setCover({ op: 'remove' })}>
          Remove
        </button>
        {cover && (
          <button type="button" className="button te-small" onClick={() => setCover(null)}>
            Keep as is
          </button>
        )}
      </div>
    </section>
  )
}
