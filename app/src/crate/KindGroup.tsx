// One kind of item in a Crate section: a page of its items at a time (a big Library
// can have tens of thousands), each with its fixes, and a selection for bulk fixes on
// Song items (Edit tags…, Mark reviewed, Remove, Download & read…, Dismiss). A fixed item leaves at once;
// the list is read again when the Crate changes.
import { Fragment, useEffect, useId, useState } from 'react'
import type { SongRow } from '../api'
import { Link } from '../router'
import { editTags } from '../tags/open'
import * as api from './api'
import type { ItemKind, ItemPage, Show } from './api'
import { ask } from './ask'
import { downloadAndRead, useDownload } from './download'
import { KIND_TITLE, PAGE_SIZE, SONG_KINDS, plural, songOf } from './kinds'
import { RecordingLinkHelp } from './RecordingLinks'
import { FixButton, ItemRow } from './Rows'
import { VersionLinkHelp } from './VersionLinks'
import type { Fix } from './Rows'

type Loaded = { page: ItemPage; generation: number }

export function KindGroup({
  kind,
  show,
  count,
  generation,
  readOnly,
  rootFolder,
}: {
  kind: ItemKind
  show: Show
  /** Its count in the overview, for the heading. */
  count: number
  /** Goes up whenever the Crate may have changed: the page is read again. */
  generation: number
  readOnly: string | null
  rootFolder: string | null
}) {
  const headingId = useId()
  const [offset, setOffset] = useState(0)
  const [loaded, setLoaded] = useState<Loaded | null>(null)
  const [error, setError] = useState<string | null>(null)
  // Subject → the generation it was fixed in: hidden from pages read before the change.
  const [fixed, setFixed] = useState<Map<string, number>>(() => new Map())
  const [selected, setSelected] = useState<Set<string>>(() => new Set())
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState<{ subject: string | null; message: string } | null>(null)
  const downloading = useDownload().running

  useEffect(() => {
    let live = true
    api.items(kind, show, offset, PAGE_SIZE).then(
      (page) => {
        if (!live || !page) return
        if (page.items.length === 0 && offset > 0 && page.total > 0) {
          // The last page emptied: go back to the page that is last now.
          setOffset(Math.floor((page.total - 1) / PAGE_SIZE) * PAGE_SIZE)
          return
        }
        setLoaded({ page, generation })
        setError(null)
      },
      (e) => live && setError(String(e)),
    )
    return () => {
      live = false
    }
  }, [kind, show, offset, generation])

  const page = loaded?.page ?? null
  const items = (page?.items ?? []).filter((i) => {
    const at = fixed.get(i.subject)
    return at === undefined || at < (loaded?.generation ?? 0)
  })
  const songs = new Map<string, SongRow>((page?.songs ?? []).map((s) => [s.id, s]))
  const selectable = SONG_KINDS.has(kind)
  const chosen = items.filter((i) => selected.has(i.subject))

  /** Runs a fix for some items; they leave at once when it works. */
  async function run(subjects: string[], work: () => Promise<unknown>, stays = false): Promise<boolean> {
    setBusy(true)
    setFailure(null)
    try {
      await work()
      if (!stays) {
        setFixed((f) => {
          const next = new Map(f)
          subjects.forEach((s) => next.set(s, generation))
          return next
        })
        setSelected((sel) => {
          const next = new Set(sel)
          subjects.forEach((s) => next.delete(s))
          return next
        })
      }
      return true
    } catch (e) {
      setFailure({ subject: subjects.length === 1 ? subjects[0] : null, message: e instanceof Error ? e.message : String(e) })
      return false
    } finally {
      setBusy(false)
    }
  }

  const fixFor = (subject: string): Fix => ({
    run: (work, options) => run([subject], work, options?.stays),
    readOnly,
    busy,
    rootFolder,
  })
  const groupFix: Fix = { run: (work) => run([], work, true), readOnly, busy, rootFolder }

  function toggle(subject: string) {
    setSelected((sel) => {
      const next = new Set(sel)
      if (next.has(subject)) next.delete(subject)
      else next.add(subject)
      return next
    })
  }
  const allChosen = items.length > 0 && chosen.length === items.length
  const chosenSongs = chosen.flatMap((i) => songOf(i) ?? [])
  const chosenSubjects = chosen.map((i) => i.subject)

  async function markAllReviewed() {
    const yes = await ask(
      'Mark every new song reviewed?',
      `${plural(count, 'song')} leave${count === 1 ? 's' : ''} new.`,
      'Mark all reviewed',
    )
    if (yes) void groupFix.run(() => api.markReviewed(null))
  }

  async function removeChosen() {
    const yes = await ask(
      `Remove ${plural(chosenSongs.length, 'missing song')}?`,
      'They leave the library and its playlists. Their plays stay in listening history.',
      'Remove',
    )
    if (yes) void run(chosenSubjects, () => api.remove(chosenSongs))
  }

  const total = page?.total ?? count
  const last = Math.min(offset + PAGE_SIZE, total)
  // Unmatched playlist entries are listed under their Playlist.
  const playlistOf = (i: number) => {
    const d = items[i]?.detail
    return d?.type === 'unmatchedEntry' ? d.playlist : null
  }

  return (
    <section className="crate-kind" aria-labelledby={headingId}>
      <div className="crate-kind-head">
        {selectable && items.length > 0 && (
          <input
            type="checkbox"
            aria-label={`Select all ${KIND_TITLE[kind]} on this page`}
            checked={allChosen}
            onChange={() => setSelected(allChosen ? new Set() : new Set(items.map((i) => i.subject)))}
          />
        )}
        <h3 id={headingId}>
          {KIND_TITLE[kind]} <span className="crate-count">{count.toLocaleString()}</span>
        </h3>
        {kind === 'new' && show === 'active' && (
          <FixButton fix={groupFix} onClick={() => void markAllReviewed()}>
            Mark all reviewed
          </FixButton>
        )}
      </div>
      {kind === 'recording_suggestion' && <RecordingLinkHelp />}
      {kind === 'version_suggestion' && <VersionLinkHelp />}
      {chosen.length > 0 && (
        <div className="crate-bulk" role="toolbar" aria-label={`${chosen.length} selected`}>
          <span className="small">{chosen.length} selected</span>
          {show === 'active' && kind === 'new' && (
            <FixButton fix={groupFix} primary onClick={() => void run(chosenSubjects, () => api.markReviewed(chosenSongs))}>
              Mark reviewed
            </FixButton>
          )}
          {show === 'active' && kind === 'by_hand' && (
            <FixButton fix={groupFix} primary onClick={() => void run(chosenSubjects, () => api.done(chosenSongs))}>
              Done
            </FixButton>
          )}
          {show === 'active' && kind === 'not_read_yet' && (
            <FixButton
              fix={{ ...groupFix, busy: busy || downloading }}
              primary
              onClick={() => void downloadAndRead(chosenSongs)}
            >
              Download & read…
            </FixButton>
          )}
          {show === 'active' && kind !== 'unimportable' && (
            <FixButton fix={groupFix} onClick={() => editTags(chosenSongs)}>
              Edit tags…
            </FixButton>
          )}
          {show === 'active' && kind === 'missing' && (
            <FixButton fix={groupFix} onClick={() => void removeChosen()}>
              Remove
            </FixButton>
          )}
          {show === 'active' ? (
            <FixButton fix={groupFix} onClick={() => void run(chosenSubjects, () => api.dismiss(kind, chosenSubjects))}>
              Dismiss
            </FixButton>
          ) : (
            <FixButton fix={groupFix} onClick={() => void run(chosenSubjects, () => api.undismiss(kind, chosenSubjects))}>
              Undismiss
            </FixButton>
          )}
          <button type="button" className="button crate-fix" onClick={() => setSelected(new Set())}>
            Clear
          </button>
        </div>
      )}
      {error && (
        <p role="alert" className="error">
          Couldn't list them: {error}
        </p>
      )}
      {failure?.subject === null && (
        <p role="alert" className="error">
          {failure.message}
        </p>
      )}
      {!page && !error && <p className="small muted crate-loading">Loading…</p>}
      <ul className="crate-items" aria-label={KIND_TITLE[kind]}>
        {items.map((item, i) => {
          const d = item.detail
          let heading = null
          if (d.type === 'unmatchedEntry' && (i === 0 || playlistOf(i - 1) !== d.playlist)) {
            heading = (
              <li className="crate-playlist">
                <Link to={{ view: 'playlist', id: d.playlist }} className="jump">
                  {d.playlistName}
                </Link>
                <span className="small muted"> · {d.relPath}</span>
              </li>
            )
          }
          return (
            <Fragment key={item.subject}>
              {heading}
              <li className={selectable ? 'crate-item selectable' : 'crate-item'}>
                {selectable && (
                  <input
                    type="checkbox"
                    aria-label="Select"
                    checked={selected.has(item.subject)}
                    onChange={() => toggle(item.subject)}
                  />
                )}
                <ItemRow item={item} songs={songs} fix={fixFor(item.subject)} />
                {failure?.subject === item.subject && (
                  <p role="alert" className="error crate-failure">
                    {failure.message}
                  </p>
                )}
              </li>
            </Fragment>
          )
        })}
      </ul>
      {total > PAGE_SIZE && (
        <div className="crate-pager">
          <span className="small muted">
            {(offset + 1).toLocaleString()}–{last.toLocaleString()} of {total.toLocaleString()}
          </span>
          <button
            type="button"
            className="button crate-fix"
            disabled={offset === 0}
            onClick={() => setOffset(Math.max(0, offset - PAGE_SIZE))}
          >
            Previous
          </button>
          <button
            type="button"
            className="button crate-fix"
            disabled={offset + PAGE_SIZE >= total}
            onClick={() => setOffset(offset + PAGE_SIZE)}
          >
            Next
          </button>
        </div>
      )}
    </section>
  )
}
