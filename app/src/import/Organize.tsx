// Where imported files go (docs/spec/import.md#organizing): into folders the way the
// library is already organized (a pattern learned from its songs, which the user can
// edit), or all into one folder; and each file's own destination, which the user can
// change.
import { useState } from 'react'
import * as api from './api'
import type { PatternView, StagedFile } from './api'

/** `path` as Import names it: a file that is converted takes its format's extension
 * (`planned` already has it). */
function storedPath(path: string, file: StagedFile): string {
  if (file.storeAs === 'keep') return path
  const ext = file.storeAs === 'flac' ? 'flac' : 'm4a'
  const slash = path.lastIndexOf('/')
  const dot = path.lastIndexOf('.')
  const stem = dot > slash + 1 ? path.slice(0, dot) : path
  return `${stem}.${ext}`
}

const FIELDS = '{album artist} {artist} {album} {title} {year} {track} {track:2} {disc} {genre}'

/** Where the pattern came from, in words. */
function sourceText(p: PatternView): string {
  switch (p.source) {
    case 'custom':
      return 'Your own pattern.'
    case 'learned':
      return `Learned from your library: it fits ${p.explained} of the ${p.checked} songs checked (${Math.round(
        p.confidence * 100,
      )}%).`
    case 'fallback':
      return p.checked
        ? `Your library has no clear pattern (the closest fits ${Math.round(p.confidence * 100)}% of the songs checked), so files go in album artist/album/track number and title.`
        : 'Your library has no songs to learn from yet, so files go in album artist/album/track number and title.'
  }
}

export function WhereFilesGo({
  pattern,
  organize,
  folder,
  busy,
  onOrganize,
  onChooseFolder,
  onError,
}: {
  pattern: PatternView
  organize: boolean
  /** The one folder, as shown ("Music/Imports"). */
  folder: string
  busy: boolean
  onOrganize: (organize: boolean) => void
  onChooseFolder: () => void
  onError: (e: string | null) => void
}) {
  const [editing, setEditing] = useState(false)
  const [template, setTemplate] = useState(pattern.template)
  const [compilations, setCompilations] = useState(pattern.compilations)

  function edit() {
    setTemplate(pattern.template)
    setCompilations(pattern.compilations)
    setEditing(true)
  }

  async function save(t: string | null, c: string | null) {
    try {
      await api.setPattern(t, c)
      onError(null)
      setEditing(false)
    } catch (e) {
      onError(String(e))
    }
  }

  return (
    <section className="import-where" aria-label="Where files go">
      <label className="import-choice">
        <input type="radio" name="import-where" checked={organize} onChange={() => onOrganize(true)} />
        Into folders, the way your library is organized
      </label>
      {organize && (
        <div className="import-pattern small">
          <p>
            {pattern.words} <span className="muted">{sourceText(pattern)}</span>
          </p>
          {editing ? (
            <form
              className="import-pattern-form"
              onSubmit={(e) => {
                e.preventDefault()
                void save(template, compilations)
              }}
            >
              <label>
                Pattern
                <input
                  className="import-pattern-input"
                  value={template}
                  spellCheck={false}
                  onChange={(e) => setTemplate(e.target.value)}
                />
              </label>
              <label>
                Compilations folder
                <input value={compilations} onChange={(e) => setCompilations(e.target.value)} />
              </label>
              <p className="muted">
                Fields: <code>{FIELDS}</code>. <code>/</code> starts a folder; text in <code>[ ]</code> shows only
                when its fields have values; the extension is added.
              </p>
              <div className="import-pattern-buttons">
                <button type="submit" className="button" disabled={busy}>
                  Save pattern
                </button>
                <button type="button" className="button" onClick={() => setEditing(false)}>
                  Cancel
                </button>
              </div>
            </form>
          ) : (
            <div className="import-pattern-buttons">
              <button type="button" className="button te-small" disabled={busy} onClick={edit}>
                Edit pattern…
              </button>
              {pattern.source === 'custom' && (
                <button type="button" className="button te-small" disabled={busy} onClick={() => void save(null, null)}>
                  Use the learned pattern
                </button>
              )}
            </div>
          )}
        </div>
      )}
      <div className="import-choice">
        <label>
          <input type="radio" name="import-where" checked={!organize} onChange={() => onOrganize(false)} />
          All into one folder: <strong>{folder}</strong>
        </label>
        {!organize && (
          <button type="button" className="button te-small" disabled={busy} onClick={onChooseFolder}>
            Choose folder…
          </button>
        )}
      </div>
    </section>
  )
}

/** One file's destination, relative to the library's folder, with a way to change it. */
export function Destination({
  file,
  organize,
  folder,
  onChange,
  onError,
}: {
  file: StagedFile
  organize: boolean
  /** The one folder, root-relative ("" for the library's folder itself). */
  folder: string
  onChange: () => void
  onError: (e: string) => void
}) {
  const shown =
    organize && file.destination === null
      ? file.planned
      : storedPath(file.destination ?? (folder ? `${folder}/${file.name}` : file.name), file)
  const [editing, setEditing] = useState(false)
  const [text, setText] = useState(shown)

  async function save(destination: string | null) {
    try {
      await api.setDestination(file.id, destination)
      setEditing(false)
      onChange()
    } catch (e) {
      onError(String(e))
    }
  }

  if (editing) {
    return (
      <form
        className="import-destination small"
        onSubmit={(e) => {
          e.preventDefault()
          void save(text.trim() ? text : null)
        }}
      >
        <label>
          <span className="import-hidden">Destination of {file.title ?? file.name}</span>
          <input
            className="import-pattern-input"
            value={text}
            spellCheck={false}
            autoFocus
            onChange={(e) => setText(e.target.value)}
          />
        </label>
        <button type="submit" className="button te-small">
          Save
        </button>
        <button type="button" className="button te-small" onClick={() => setEditing(false)}>
          Cancel
        </button>
      </form>
    )
  }
  return (
    <div className="import-destination small">
      <span className="muted">Goes to</span> <span className="import-path">{shown}</span>
      {organize && file.renamed && <span className="muted"> (a number was added: that name is taken)</span>}
      <button
        type="button"
        className="import-link"
        onClick={() => {
          setText(shown)
          setEditing(true)
        }}
      >
        Change…
      </button>
      {file.destination !== null && (
        <button type="button" className="import-link" onClick={() => void save(null)}>
          {organize ? 'Use the pattern' : 'Use the folder'}
        </button>
      )}
    </div>
  )
}
