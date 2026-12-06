// The Import page (docs/spec/import.md): the files staged for import, each with its
// Tags, gaps and problems, and whether its audio is already in the library; the tag
// editor and online lookup work on them without touching the originals; Import copies
// them into the library's folder, and then offers to move the originals to the Trash.
import { useCallback, useEffect, useMemo, useState, type ReactNode } from 'react'
import { open } from '@tauri-apps/plugin-dialog'
import * as app from '../api'
import type { Library } from '../library'
import { showToast } from '../playlists/store'
import { formatDuration } from '../format'
import { useRouter } from '../routes'
import { summaryText } from '../tags/api'
import { FIELD_LABEL, SOURCE_LABEL } from '../crate/suggested'
import { EXPLANATIONS } from '../crate/unimportable'
import * as api from './api'
import type { Duplicate, ImportReport, ImportView, StagedFile, StagedSuggestion, Trashed } from './api'
import { ImportButtons } from './ImportControls'
import { Destination, WhereFilesGo } from './Organize'
import { editStaged } from './open'
import { reportText } from './stage'
import './import.css'

/** Checklist fields, as the gaps column names them. */
const GAP_LABEL: Record<string, string> = {
  TITLE: 'title',
  ARTIST: 'artist',
  ALBUM: 'album',
  ALBUMARTIST: 'album artist',
  GENRE: 'genre',
  STYLE: 'style',
  YEAR: 'year',
  COVER: 'cover',
}

const gapLabel = (field: string) => GAP_LABEL[field] ?? field.toLowerCase()

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`

/** The staged files, read again whenever they or the library's songs change. */
function useImportView() {
  const [view, setView] = useState<ImportView | null>(null)
  const [error, setError] = useState<string | null>(null)
  const load = useCallback(() => {
    api.view().then(
      (v) => {
        setView(v)
        setError(null)
      },
      (e) => setError(String(e)),
    )
  }, [])
  useEffect(() => {
    load()
    const stops = [api.onEvent('import-changed', load), app.on('songs-changed', load), app.on('library-status', load)]
    return () => stops.forEach((stop) => stop())
  }, [load])
  return { view, error, reload: load }
}

/** Whether Import will take this file, and if not why. */
function blockedBy(file: StagedFile): string | null {
  if (file.problem) return "Can't be played"
  if (file.originalGone) return 'Original not found'
  if (file.duplicates.length && file.duplicate === 'skip') return 'Skipped'
  return null
}

export function ImportPage({ library }: { library: Library }) {
  const { view, error, reload } = useImportView()
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [folder, setFolder] = useState<string | null>(null)
  const [organize, setOrganize] = useState(true)
  const [busy, setBusy] = useState<string | null>(null)
  const [problem, setProblem] = useState<string | null>(null)
  const [report, setReport] = useState<ImportReport | null>(null)
  const [trashed, setTrashed] = useState<Trashed | null>(null)
  const { navigate } = useRouter()

  useEffect(
    () =>
      api.onEvent<api.ImportProgress>('import-progress', (p) =>
        // Only while an Import runs: a late event must not bring the message back.
        setBusy((b) => (b?.startsWith('Importing') ? `Importing ${p.done} of ${p.total}…` : b)),
      ),
    [],
  )

  const files = useMemo(() => view?.files ?? [], [view])
  // Selection that is still staged.
  const chosen = files.filter((f) => selected.has(f.id)).map((f) => f.id)
  const acting = chosen.length ? chosen : files.map((f) => f.id)
  const importable = files.filter((f) => !blockedBy(f)).length
  const libraryOpen = library.status.state === 'open'

  function toggle(id: string) {
    setSelected((s) => {
      const next = new Set(s)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  }

  async function act(what: string, run: () => Promise<void>) {
    setBusy(what)
    setProblem(null)
    try {
      await run()
    } catch (e) {
      setProblem(String(e))
    } finally {
      setBusy(null)
    }
  }

  async function chooseFolder() {
    if (!view) return
    const picked = await open({ directory: true, multiple: false, defaultPath: view.rootFolder, title: 'Import into' })
    if (typeof picked !== 'string') return
    if (!within(view.rootFolder, picked)) {
      setProblem("Choose a folder inside your library's folder.")
      return
    }
    setProblem(null)
    setFolder(picked === view.rootFolder ? null : picked)
  }

  const runImport = () =>
    act('Importing…', async () => {
      setTrashed(null)
      const done = await api.run(organize ? null : folder, organize)
      setReport(done)
      setSelected(new Set())
      showToast(reportText(done))
    })

  const lookUp = () =>
    act('Looking up online…', async () => {
      const found = await api.lookUp(acting)
      showToast(
        found.suggestions
          ? `${plural(found.suggestions, 'suggestion')} found`
          : found.tooLittle
            ? 'Nothing to look up with: add an artist, and an album or title'
            : 'Nothing found online',
      )
    })

  const remove = () =>
    act('Removing…', async () => {
      await api.remove(acting)
      setSelected(new Set())
    })

  if (!libraryOpen) {
    return (
      <section className="page-body import">
        <h1 className="page-title">Import</h1>
        <p className="empty muted">Open a library first: files are imported into its folder.</p>
      </section>
    )
  }

  return (
    <section className="page-body import">
      <div className="import-head">
        <h1 className="page-title">Import</h1>
        <ImportButtons files="Add files…" folder="Add a folder…" />
      </div>

      {view?.readOnly && (
        <p className="import-readonly muted" role="note">
          This library is open read-only, so nothing can be imported into it now. You can still prepare files
          here and import them once it is open for changes.
        </p>
      )}
      {(error || problem) && (
        <p role="alert" className="error">
          {problem ?? error}
        </p>
      )}

      {report && (
        <ImportDone
          report={report}
          trashed={trashed}
          onTrash={() =>
            act('Moving the originals to the Trash…', async () => {
              const done = await api.trashOriginals()
              setTrashed(done)
            })
          }
          onShow={(song) => navigate({ view: 'files', song })}
        />
      )}

      {!view ? (
        !error && <p className="muted">Loading…</p>
      ) : files.length === 0 ? (
        <p className="empty muted">
          Drop audio files or folders anywhere in the window, or add them with the buttons above. Nothing enters
          your library until you press Import; your files are only read.
        </p>
      ) : (
        <>
          <div className="import-toolbar">
            <label className="import-check">
              <input
                type="checkbox"
                checked={chosen.length === files.length}
                ref={(el) => {
                  if (el) el.indeterminate = chosen.length > 0 && chosen.length < files.length
                }}
                onChange={(e) => setSelected(e.target.checked ? new Set(files.map((f) => f.id)) : new Set())}
              />
              {chosen.length ? `${chosen.length} selected` : `${plural(files.length, 'file')}`}
            </label>
            <button type="button" className="button" disabled={!!busy} onClick={() => editStaged(acting)}>
              Edit tags…
            </button>
            <button type="button" className="button" disabled={!!busy} onClick={() => void lookUp()}>
              Look up online…
            </button>
            <button type="button" className="button" disabled={!!busy} onClick={() => void remove()}>
              Remove from import
            </button>
          </div>

          <WhereFilesGo
            pattern={view.pattern}
            organize={organize}
            folder={folderName(view.rootFolder, folder)}
            busy={!!busy}
            onOrganize={setOrganize}
            onChooseFolder={() => void chooseFolder()}
            onError={setProblem}
          />

          <div className="import-list" role="list" aria-label="Files to import">
            {files.map((file) => (
              <StagedRow
                key={file.id}
                file={file}
                selected={selected.has(file.id)}
                onToggle={() => toggle(file.id)}
                onChange={reload}
                onError={setProblem}
                destination={
                  <Destination
                    file={file}
                    organize={organize}
                    folder={relativeFolder(view.rootFolder, folder)}
                    onChange={reload}
                    onError={setProblem}
                  />
                }
              />
            ))}
          </div>

          <div className="import-foot">
            <span className="import-spacer" />
            {busy && (
              <span className="muted" role="status">
                {busy}
              </span>
            )}
            <button
              type="button"
              className="button pl-primary"
              disabled={!!busy || view.readOnly || importable === 0}
              title={view.readOnly ? 'This library is open read-only' : undefined}
              onClick={() => void runImport()}
            >
              {importable === files.length ? 'Import' : `Import ${plural(importable, 'file')}`}
            </button>
          </div>
        </>
      )}
    </section>
  )
}

/** Whether `path` is `root` or inside it. */
function within(root: string, path: string): boolean {
  const norm = (p: string) => p.replace(/[\\/]+$/, '')
  const r = norm(root)
  return path === r || path.startsWith(`${r}/`) || path.startsWith(`${r}\\`)
}

/** "" or "Imports": the folder files go into, relative to the root folder. */
function relativeFolder(root: string, folder: string | null): string {
  if (!folder) return ''
  return folder.slice(root.replace(/[\\/]+$/, '').length + 1).replace(/\\/g, '/')
}

/** "Music" or "Music/Imports": the folder files go into. */
function folderName(root: string, folder: string | null): string {
  const name = root.split(/[\\/]/).filter(Boolean).pop() ?? root
  if (!folder) return name
  return `${name}/${folder.slice(root.replace(/[\\/]+$/, '').length + 1).replace(/\\/g, '/')}`
}

function ImportDone({
  report,
  trashed,
  onTrash,
  onShow,
}: {
  report: ImportReport
  trashed: Trashed | null
  onTrash: () => void
  onShow: (song: string) => void
}) {
  const originals = report.imported.filter((i) => i.original).length
  const notes = report.imported.filter((i) => i.note)
  return (
    <section className="import-done" aria-label="Import finished">
      <p>{reportText(report)}</p>
      {report.imported.length > 0 && (
        <p className="small">
          <button type="button" className="import-link" onClick={() => onShow(report.imported[0].song)}>
            Show in Files
          </button>
        </p>
      )}
      {notes.map((n) => (
        <p key={n.file} className="small muted">
          {n.name}: {n.note}
        </p>
      ))}
      {report.failed.map((f) => (
        <p key={f.file} className="small error">
          {f.name}: {f.reason}
        </p>
      ))}
      {originals > 0 &&
        (trashed ? (
          <p className="small">
            {plural(trashed.moved, 'original')} moved to the Trash
            {trashed.failed.length > 0 && ` · ${trashed.failed.length} couldn't be: ${trashed.failed[0].reason}`}
          </p>
        ) : (
          <p className="small">
            Your files were copied; the originals are where they were.{' '}
            <button type="button" className="button" onClick={onTrash}>
              Move the originals to the Trash
            </button>
          </p>
        ))}
    </section>
  )
}

function StagedRow({
  file,
  selected,
  onToggle,
  onChange,
  onError,
  destination,
}: {
  file: StagedFile
  selected: boolean
  onToggle: () => void
  onChange: () => void
  onError: (e: string) => void
  /** Where it goes, and a way to change that. */
  destination: ReactNode
}) {
  const [showSuggestions, setShowSuggestions] = useState(false)
  const title = file.title ?? file.name
  async function setDuplicate(choice: Duplicate) {
    try {
      await api.setDuplicate([file.id], choice)
      onChange()
    } catch (e) {
      onError(String(e))
    }
  }
  return (
    <div role="listitem" className={`import-row${selected ? ' selected' : ''}`} aria-label={title}>
      <input type="checkbox" checked={selected} onChange={onToggle} aria-label={`Select ${title}`} />
      <div className="import-main">
        <div className="import-line">
          <strong>{title}</strong>
          <span className="muted">{file.artist ?? 'No artist'}</span>
          <span className="muted">{file.album ?? 'No album'}</span>
          <span className="muted import-meta">
            {formatDuration(file.durationMs)} · {file.format}
            {file.edited && ' · edited'}
          </span>
        </div>
        <div className="small muted import-name" title={file.original ?? undefined}>
          {file.name}
        </div>
        {destination}
        {file.problem && (
          <p className="small error">
            Can't be played: {EXPLANATIONS[file.problem.cause]?.why ?? file.problem.detail} It won't be imported.
          </p>
        )}
        {file.originalGone && !file.problem && (
          <p className="small error">Its original can no longer be found, so it can't be imported.</p>
        )}
        {file.readOnlyTags && (
          <p className="small muted">Its tags are partly damaged, so they can't be edited here.</p>
        )}
        {(file.gaps.length > 0 || file.loose) && (
          <p className="small muted import-gaps">
            {file.gaps.length > 0 && <>Missing: {file.gaps.map(gapLabel).join(', ')}</>}
            {file.gaps.length > 0 && file.loose && ' · '}
            {file.loose && 'No album (a loose track)'}
          </p>
        )}
        {file.duplicates.length > 0 && (
          <div className="import-duplicate small">
            <span>
              Already in your library
              {file.duplicates[0].title ? `: ${file.duplicates[0].title}` : ''}{' '}
              <span className="muted">({file.duplicates[0].relPath})</span>
            </span>
            <label>
              <span className="import-hidden">What to do with {title}</span>
              <select value={file.duplicate} onChange={(e) => void setDuplicate(e.target.value as Duplicate)}>
                <option value="skip">Skip</option>
                <option value="replace">Replace</option>
                <option value="keepBoth">Keep both</option>
              </select>
            </label>
          </div>
        )}
        {file.suggestions.length > 0 && (
          <div className="small">
            <button type="button" className="import-link" onClick={() => setShowSuggestions((s) => !s)}>
              {plural(file.suggestions.length, 'suggestion')} from online lookup
            </button>
            {showSuggestions && <Suggestions file={file} onChange={onChange} onError={onError} />}
          </div>
        )}
      </div>
      <div className="import-actions">
        <button type="button" className="button" onClick={() => editStaged([file.id])}>
          Edit tags…
        </button>
      </div>
    </div>
  )
}

function suggestionText(s: StagedSuggestion): string {
  return s.field === 'COVER' ? 'a front cover' : s.suggested.join('; ')
}

function Suggestions({ file, onChange, onError }: { file: StagedFile; onChange: () => void; onError: (e: string) => void }) {
  async function run(action: () => Promise<unknown>) {
    try {
      await action()
      onChange()
    } catch (e) {
      onError(String(e))
    }
  }
  const accept = (fields: StagedSuggestion['field'][]) =>
    run(async () => showToast(summaryText(await api.accept(file.id, fields))))
  return (
    <ul className="import-suggestions">
      {file.suggestions.map((s) => (
        <li key={s.field}>
          <span>
            {FIELD_LABEL[s.field]}: {s.current.length ? <s>{s.current.join('; ')}</s> : <em>empty</em>} →{' '}
            <strong>{suggestionText(s)}</strong>{' '}
            <span className="muted">
              ({SOURCE_LABEL[s.source]}, {s.releaseTitle})
            </span>
          </span>
          <button type="button" className="button te-small" onClick={() => void accept([s.field])}>
            Accept
          </button>
          <button type="button" className="button te-small" onClick={() => void run(() => api.dismiss(file.id, [s.field]))}>
            Dismiss
          </button>
        </li>
      ))}
      {file.suggestions.length > 1 && (
        <li>
          <button type="button" className="button te-small" onClick={() => void accept(file.suggestions.map((s) => s.field))}>
            Accept all
          </button>
        </li>
      )}
    </ul>
  )
}
