// The Crate's "Suggested tags" group (#109, docs/spec/housekeeping-crate.md): what
// online lookup (docs/spec/metadata-lookup.md) found for Songs with Tag gaps, by Album
// and Song, each field's current value beside the suggestion with its source and
// release, and the suggested cover. Accepting writes through the tag editor's save
// (`saveEdits`: write guard, cloud-download question, conflicts, Undo, failures to
// Problems); nothing here writes a file another way.
import { useCallback, useEffect, useMemo, useState } from 'react'
import * as app from '../api'
import * as lookup from '../lookup/api'
import type { LookupStatus, Suggestion, SuggestionPage } from '../lookup/api'
import { activityText } from '../lookup/lookUp'
import { Prompt } from '../playlists/Overlays'
import { openDialog } from '../playlists/store'
import { songName } from '../player'
import { Link } from '../router'
import { saveEdits } from '../tags/saveFlow'
import { CloudBadge } from '../views/SongTable'
import { plural } from './kinds'
import { FIELD_LABEL, PAGE, SOURCE_LABEL, groupSuggestions, suggestionCount, valueText } from './suggested'
import { useRead } from './suggestionsRead'
import type { SongSuggestions, SuggestionGroup } from './suggested'

// ---- Covers ----

/** A suggested cover's image (by its SHA-256), read once while the app runs. */
const covers = new Map<string, Promise<string | null>>()

function coverUrl(item: Suggestion): Promise<string | null> {
  const sha = item.suggested[0] ?? `id:${item.id}`
  let url = covers.get(sha)
  if (!url) {
    url = lookup.suggestionCover(item.id).then(
      (bytes) =>
        bytes && bytes.byteLength > 0
          ? URL.createObjectURL(new Blob([bytes], item.mediaType ? { type: item.mediaType } : {}))
          : null,
      () => null,
    )
    // Not found (yet) is asked again next time.
    url.then((u) => u === null && covers.delete(sha), () => covers.delete(sha))
    covers.set(sha, url)
  }
  return url
}

/** The cover's image URL; null when this device doesn't have it, undefined while read. */
function useCover(item: Suggestion): string | null | undefined {
  const [shown, setShown] = useState<{ id: number; url: string | null } | null>(null)
  useEffect(() => {
    let gone = false
    void coverUrl(item).then((url) => !gone && setShown({ id: item.id, url }))
    return () => {
      gone = true
    }
  }, [item])
  return shown?.id === item.id ? shown.url : undefined
}

/** The suggested cover, small; a click shows it large. */
function CoverThumb({ item, where }: { item: Suggestion; where: string }) {
  const url = useCover(item)
  if (url === undefined) return <span className="small muted">…</span>
  if (url === null) return <span className="small muted">An image this computer doesn't have</span>
  const from = `${SOURCE_LABEL[item.source]} · ${item.releaseTitle}`
  return (
    <button
      type="button"
      className="crate-suggest-cover"
      aria-label={`Show the suggested cover for ${where} larger`}
      onClick={() =>
        openDialog((close) => (
          <Prompt
            title="Suggested cover"
            onCancel={close}
            actions={
              <button type="button" className="button" autoFocus onClick={close}>
                Close
              </button>
            }
          >
            <img className="crate-suggest-cover-large" src={url} alt={`Suggested cover for ${where}`} />
            <p className="small muted">{from}</p>
          </Prompt>
        ))
      }
    >
      <img src={url} alt={`Suggested cover for ${where}`} />
    </button>
  )
}

// ---- Status ----

/** What lookup is doing, with a way to Settings when it is off. */
function LookupStatusLine() {
  const [status, setStatus] = useState<LookupStatus | null>(null)
  useEffect(() => {
    const read = () =>
      Promise.resolve()
        .then(lookup.lookupStatus)
        .then(
          (s) => setStatus(s ?? null),
          () => setStatus(null),
        )
    read()
    const stops = [app.on('lookup-status', read), app.on('lookup-suggestions-changed', read)]
    return () => stops.forEach((stop) => stop())
  }, [])
  if (!status) return null
  if (status.activity === 'off') {
    return (
      <p className="small muted crate-suggest-status" role="status">
        Looking up missing tags and covers online is off.{' '}
        <Link to={{ view: 'settings' }} className="jump">
          Turn it on in Settings
        </Link>
      </p>
    )
  }
  return (
    <p className="small muted crate-suggest-status" role="status">
      Online lookup: {activityText(status)}
      {status.queued > 0 && ` ${plural(status.queued, 'song')} asked for first.`}
      {status.discogsRefused && (
        <>
          {' '}
          Discogs refused the token:{' '}
          <Link to={{ view: 'settings' }} className="jump">
            check it in Settings
          </Link>
        </>
      )}
    </p>
  )
}

// ---- The group ----

const songLabel = (s: SongSuggestions) => (s.song ? songName(s.song) : 'a song no longer in the library')
const idsOf = (songs: SongSuggestions[]) => songs.flatMap((s) => s.items.map((i) => i.id))

export function SuggestedTags({ readOnly }: { readOnly: string | null }) {
  const [limit, setLimit] = useState(PAGE)
  const ask = useCallback(() => lookup.suggestions(0, limit), [limit])
  const { value: page, error: readError, reload } = useRead<SuggestionPage>(ask)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const groups = useMemo(() => (page ? groupSuggestions(page) : []), [page])

  async function run(work: () => Promise<unknown>, failed: string) {
    setBusy(true)
    setError(null)
    try {
      await work()
    } catch (e) {
      setError(`${failed}: ${e}`)
    } finally {
      setBusy(false)
      reload()
    }
  }

  /** Accepts suggestions through the tag editor's save, one edit (one Undo) for all. */
  const accept = (ids: number[]) =>
    run(async () => {
      const edits = await lookup.acceptSuggestions(ids)
      if (!edits?.length) return
      const summary = await saveEdits(edits)
      if (!summary || summary.saved === 0) return
      // A saved Song's other suggestions are hidden until it is looked up again (its
      // file changed): ask for that now, so the ones not accepted come back.
      const taken = new Set(ids)
      const saved = new Set(edits.flatMap((e) => e.request.songs))
      const rest = groups
        .flatMap((g) => g.songs)
        .filter((s) => saved.has(s.id) && s.items.some((i) => !taken.has(i.id)))
        .map((s) => s.id)
      if (rest.length > 0) await lookup.lookUpSongs(rest).catch(() => {})
    }, "Couldn't accept")

  const dismiss = (ids: number[]) => run(() => lookup.dismissSuggestions(ids), "Couldn't dismiss")

  const off = busy || readOnly !== null
  const fix = { off, why: readOnly ?? undefined, accept, dismiss }
  const shown = suggestionCount(groups)
  return (
    <div className="crate-suggest">
      <LookupStatusLine />
      {readOnly && <p className="small muted crate-suggest-readonly">Accepting and dismissing are off: {readOnly}</p>}
      {(error ?? readError) && (
        <p role="alert" className="error">
          {error ?? `Couldn't list them: ${readError}`}
        </p>
      )}
      {!page && !readError && <p className="small muted crate-loading">Loading…</p>}
      {page && page.total === 0 && <p className="small muted crate-nothing">No suggestions.</p>}
      {groups.map((g) => (
        <AlbumSuggestions key={g.key} group={g} fix={fix} />
      ))}
      {page && shown < page.total && (
        <div className="crate-pager">
          <span className="small muted">
            {shown.toLocaleString()} of {plural(page.total, 'suggestion')}
          </span>
          <button type="button" className="button crate-fix" onClick={() => setLimit(limit + PAGE)}>
            Show more
          </button>
        </div>
      )}
    </div>
  )
}

type Fixes = {
  off: boolean
  why: string | undefined
  accept: (ids: number[]) => Promise<void>
  dismiss: (ids: number[]) => Promise<void>
}

function Fix({ fix, onClick, label, children, primary }: { fix: Fixes; onClick: () => void; label: string; children: string; primary?: boolean }) {
  return (
    <button
      type="button"
      className={primary ? 'button crate-fix pl-primary' : 'button crate-fix'}
      disabled={fix.off}
      title={fix.why}
      aria-label={label}
      onClick={onClick}
    >
      {children}
    </button>
  )
}

function AlbumSuggestions({ group, fix }: { group: SuggestionGroup; fix: Fixes }) {
  const where = group.album ?? songLabel(group.songs[0])
  const ids = idsOf(group.songs)
  const whole = group.album && group.songs.length > 1
  return (
    <section className="crate-kind crate-suggest-album" aria-label={group.album ? `Album ${group.album}` : where}>
      <div className="crate-kind-head">
        {group.cover && <CoverThumb item={group.cover} where={where} />}
        <div className="crate-body">
          <h3>{group.album ?? 'On no album'}</h3>
          <span className="small muted">
            From{' '}
            {group.releases.map((r, i) => (
              <span key={`${r.source}:${r.id}`}>
                {i > 0 && ' · '}
                {SOURCE_LABEL[r.source]}: {r.title}
              </span>
            ))}
          </span>
        </div>
        {whole && (
          <div className="crate-actions">
            <Fix fix={fix} primary label={`Accept all for the album ${where}`} onClick={() => void fix.accept(ids)}>
              Accept all
            </Fix>
            <Fix fix={fix} label={`Dismiss all for the album ${where}`} onClick={() => void fix.dismiss(ids)}>
              Dismiss all
            </Fix>
          </div>
        )}
      </div>
      <ul className="crate-items">
        {group.songs.map((s) => (
          <SongSuggestionsRow key={s.id} songs={s} fix={fix} />
        ))}
      </ul>
    </section>
  )
}

function SongSuggestionsRow({ songs: s, fix }: { songs: SongSuggestions; fix: Fixes }) {
  const name = songLabel(s)
  const ids = s.items.map((i) => i.id)
  return (
    <li className="crate-suggest-song">
      <div className="crate-suggest-song-head">
        {s.song ? (
          <span className="crate-song">
            <Link to={{ view: 'song', id: s.id }} className="jump ell">
              {name}
            </Link>
            {s.song.artist && <span className="ell muted"> · {s.song.artist}</span>}
            {s.song.cloudOnly && <CloudBadge />}
            <span className="ell small muted crate-path">{s.song.relPath}</span>
          </span>
        ) : (
          <span className="muted">A song no longer in the library</span>
        )}
        <div className="crate-actions">
          <Fix fix={fix} primary label={`Accept all for ${name}`} onClick={() => void fix.accept(ids)}>
            Accept all
          </Fix>
          <Fix fix={fix} label={`Dismiss all for ${name}`} onClick={() => void fix.dismiss(ids)}>
            Dismiss all
          </Fix>
        </div>
      </div>
      <table className="crate-suggest-fields" aria-label={`Suggestions for ${name}`}>
        <thead className="crate-visually-hidden">
          <tr>
            <th scope="col">Field</th>
            <th scope="col">Now</th>
            <th scope="col">Suggested</th>
            <th scope="col">From</th>
            <th scope="col">Fixes</th>
          </tr>
        </thead>
        <tbody>
          {s.items.map((item) => {
            const label = FIELD_LABEL[item.field]
            const current = item.field === 'COVER' ? null : valueText(item.current)
            return (
              <tr key={item.id}>
                <th scope="row">{label}</th>
                <td className="crate-suggest-now">
                  {current ?? <span className="muted">{item.field === 'COVER' ? 'none' : 'empty'}</span>}
                </td>
                <td className="crate-suggest-new">
                  <span aria-hidden="true" className="muted">
                    →{' '}
                  </span>
                  {item.field === 'COVER' ? <CoverThumb item={item} where={name} /> : valueText(item.suggested)}
                </td>
                <td className="small muted" title={`Confidence ${Math.round(item.confidence * 100)}%`}>
                  {SOURCE_LABEL[item.source]} · {item.releaseTitle}
                </td>
                <td>
                  <div className="crate-actions">
                    <Fix fix={fix} label={`Accept ${label} for ${name}`} onClick={() => void fix.accept([item.id])}>
                      Accept
                    </Fix>
                    <Fix fix={fix} label={`Dismiss ${label} for ${name}`} onClick={() => void fix.dismiss([item.id])}>
                      Dismiss
                    </Fix>
                  </div>
                </td>
              </tr>
            )
          })}
        </tbody>
      </table>
    </li>
  )
}
