// One Crate item: what it says, and its fixes, by kind (docs/spec/housekeeping-crate.md,
// "Sections, most urgent first"). Every fix goes through `fix.run`, which marks the item
// fixed (it leaves the list at once) or shows why it couldn't be.
import { createElement, useState } from 'react'
import type { MouseEvent, ReactNode } from 'react'
import { open as chooseFile } from '@tauri-apps/plugin-dialog'
import type { SongRow } from '../api'
import { parentFolder } from '../folder'
import { Menu, MenuItem } from '../playlists/Overlays'
import { openDialog, showToast } from '../playlists/store'
import { songName } from '../player'
import { Link } from '../router'
import { useRouter } from '../routes'
import * as tags from '../tags/api'
import type { SaveSummary } from '../tags/api'
import { editTags } from '../tags/open'
import { CloudBadge } from '../views/SongTable'
import * as api from './api'
import type { Item } from './api'
import { ask } from './ask'
import { FindDialog, NoteDialog } from './Dialogs'
import { VARIANT_FIELD, fieldName, plural } from './kinds'
import { decideLink, decideVersion } from './decide'
import { RecordingSuggestion } from './RecordingLinks'
import { UnimportableReason } from './UnimportableReason'
import { VersionSuggestion } from './VersionLinks'

export type Fix = {
  /**
   * Runs a fix. Resolves true when it worked: then, unless `stays`, the item leaves the
   * list at once. A failure is shown with the item.
   */
  run: (work: () => Promise<unknown>, options?: { stays?: boolean }) => Promise<boolean>
  /** Why fixes are off (a read-only Library), or null. */
  readOnly: string | null
  busy: boolean
  /** The Root Folder, for Relink…'s file chooser. */
  rootFolder: string | null
}

const date = (ms: number) =>
  new Date(ms).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' })

/** A button that changes the Library: off while busy or read-only, saying why. */
export function FixButton({
  fix,
  onClick,
  children,
  primary,
  label,
}: {
  fix: Fix
  onClick: (e: MouseEvent<HTMLButtonElement>) => void
  children: ReactNode
  primary?: boolean
  label?: string
}) {
  return (
    <button
      type="button"
      className={primary ? 'button crate-fix pl-primary' : 'button crate-fix'}
      disabled={fix.busy || fix.readOnly !== null}
      title={fix.readOnly ?? undefined}
      aria-label={label}
      onClick={onClick}
    >
      {children}
    </button>
  )
}

function SongLabel({ song, id }: { song: SongRow | undefined; id: string }) {
  if (!song) return <span className="muted">A Song no longer in the Library</span>
  return (
    <span className="crate-song">
      <Link to={{ view: 'song', id }} className="jump ell">
        {songName(song)}
      </Link>
      {song.artist && <span className="ell muted"> · {song.artist}</span>}
      {song.cloudOnly && <CloudBadge />}
      <span className="ell small muted crate-path">{song.relPath}</span>
    </span>
  )
}

/** Opens Files at the song: its folders expanded, its row highlighted. */
function ShowInFiles({ song, relPath }: { song: string; relPath: string | undefined }) {
  const { navigate } = useRouter()
  if (relPath === undefined) return null
  return (
    <button type="button" className="button crate-fix" onClick={() => navigate({ view: 'files', song })}>
      Show in Files
    </button>
  )
}

function EditTagsButton({ fix, songs, label = 'Edit tags…' }: { fix: Fix; songs: string[]; label?: string }) {
  return (
    <FixButton fix={fix} onClick={() => editTags(songs)}>
      {label}
    </FixButton>
  )
}

/** A tag write's outcome: true when everything was written. */
function wrote(summary: SaveSummary): boolean {
  return summary.failed.length === 0 && summary.skipped.length === 0 && summary.conflicts.length === 0
}

const cloudSkipped = (summary: SaveSummary) =>
  summary.skipped.filter((r) => r.result.kind === 'skipped' && r.result.reason.startsWith('Cloud-only')).length

/**
 * A fix that writes Tags (Retry write, Pick the spelling to keep): asks before
 * downloading cloud-only files, and keeps the item when anything wasn't written.
 */
async function writeTags(fix: Fix, write: (allowDownloads: boolean) => Promise<SaveSummary>) {
  let first: SaveSummary | null = null
  const ok = await fix.run(async () => {
    first = await write(false)
    if (!wrote(first)) throw new Error(tags.summaryText(first))
    showToast(tags.summaryText(first))
  })
  const summary = first as SaveSummary | null
  if (ok || !summary) return
  const cloud = cloudSkipped(summary)
  if (cloud === 0) return
  const yes = await ask(
    'Download cloud-only files?',
    `${plural(cloud, 'cloud-only file')} must be downloaded before ${cloud === 1 ? 'it' : 'they'} can be written.`,
    'Download and write',
  )
  if (!yes) return
  await fix.run(async () => {
    const again = await write(true)
    if (!wrote(again)) throw new Error(tags.summaryText(again))
    showToast(tags.summaryText(again))
  })
}

/** What the item says, and its fixes. `songs`: the page's Songs by id. */
export function ItemRow({ item, songs, fix }: { item: Item; songs: Map<string, SongRow>; fix: Fix }) {
  const d = item.detail
  const dismiss = (
    <FixButton fix={fix} onClick={() => void fix.run(() => api.dismiss(item.kind, [item.subject]))}>
      Dismiss
    </FixButton>
  )
  if (item.dismissed) {
    return (
      <Row
        body={<Body item={item} songs={songs} />}
        actions={
          <FixButton fix={fix} onClick={() => void fix.run(() => api.undismiss(item.kind, [item.subject]))}>
            Undismiss
          </FixButton>
        }
      />
    )
  }
  let actions: ReactNode
  switch (d.type) {
    case 'writeFailure':
      actions = (
        <>
          <FixButton fix={fix} primary onClick={() => void writeTags(fix, (allow) => tags.retryWrite(d.id, allow))}>
            Retry write
          </FixButton>
          <EditTagsButton fix={fix} songs={[d.song]} />
          <ShowInFiles song={d.song} relPath={songs.get(d.song)?.relPath} />
          {dismiss}
        </>
      )
      break
    case 'song':
      actions =
        item.kind === 'new' ? (
          <>
            <FixButton fix={fix} primary onClick={() => void fix.run(() => api.markReviewed([d.song]))}>
              Mark reviewed
            </FixButton>
            <EditTagsButton fix={fix} songs={[d.song]} />
            {dismiss}
          </>
        ) : item.kind === 'loose_track' ? (
          <>
            <EditTagsButton fix={fix} songs={[d.song]} label="Add an Album…" />
            {dismiss}
          </>
        ) : item.kind === 'not_read_yet' ? (
          dismiss
        ) : (
          <>
            <ShowInFiles song={d.song} relPath={songs.get(d.song)?.relPath} />
            {dismiss}
          </>
        )
      break
    case 'unimportable':
      actions = (
        <>
          <ShowInFiles song={d.song} relPath={songs.get(d.song)?.relPath} />
          {dismiss}
        </>
      )
      break
    case 'missing':
      actions = <MissingFixes item={item} song={d.song} copies={d.copies} songs={songs} fix={fix} dismiss={dismiss} />
      break
    case 'unresolvedMatch':
      actions = dismiss
      break
    case 'recordingSuggestion':
      actions = (
        <>
          <FixButton fix={fix} primary onClick={() => void decideLink(fix, d, songs, 'accept')}>
            Accept link
          </FixButton>
          <FixButton fix={fix} onClick={() => void decideLink(fix, d, songs, 'reject')}>
            Reject link
          </FixButton>
        </>
      )
      break
    case 'versionSuggestion':
      actions = (
        <>
          <FixButton fix={fix} primary onClick={() => void decideVersion(fix, d, songs, 'accept')}>
            Accept link
          </FixButton>
          <FixButton fix={fix} onClick={() => void decideVersion(fix, d, songs, 'reject')}>
            Reject link
          </FixButton>
        </>
      )
      break
    case 'playlistChanged':
      actions = (
        <>
          <FixButton
            fix={fix}
            onClick={async () => {
              const yes = await ask(
                `Re-import ${d.playlistName}?`,
                `The Playlist gets the entries of ${d.relPath} as it is now, replacing its own, changes made here included.`,
                'Re-import',
              )
              if (!yes) return
              void fix.run(async () => {
                const done = await api.reimportPlaylist(d.relPath)
                const unmatched = done.unresolved.length
                showToast(
                  `Re-imported ${plural(done.entries, 'entry', 'entries')} into ${d.playlistName}` +
                    (unmatched ? ` · ${unmatched} matched no Song` : ''),
                )
              })
            }}
          >
            Re-import
          </FixButton>
          <FixButton fix={fix} onClick={() => void fix.run(() => api.keepMyPlaylist(d.relPath))}>
            Keep mine
          </FixButton>
          {dismiss}
        </>
      )
      break
    case 'unmatchedEntry':
      actions = (
        <>
          <FixButton
            fix={fix}
            primary
            onClick={() =>
              openDialog((close) =>
                createElement(FindDialog, {
                  entry: d.entry,
                  playlistName: d.playlistName,
                  close,
                  onPick: async (song: SongRow) => {
                    const ok = await fix.run(() => api.findEntry(item.subject, song.id))
                    if (ok) showToast(`Added ${songName(song)} to ${d.playlistName}`)
                  },
                }),
              )
            }
          >
            Find…
          </FixButton>
          <FixButton fix={fix} onClick={() => void fix.run(() => api.removeEntry(item.subject))}>
            Remove entry
          </FixButton>
          {dismiss}
        </>
      )
      break
    case 'tagGap':
      actions = (
        <>
          <EditTagsButton fix={fix} songs={[d.song]} />
          {dismiss}
        </>
      )
      break
    case 'byHand':
      actions = (
        <>
          <FixButton fix={fix} primary onClick={() => void fix.run(() => api.done([d.song]))}>
            Done
          </FixButton>
          <FixButton
            fix={fix}
            onClick={() =>
              openDialog((close) =>
                createElement(NoteDialog, {
                  title: 'Edit note',
                  action: 'Save',
                  initial: d.note,
                  close,
                  onSubmit: async (note: string) => {
                    const ok = await fix.run(() => api.setNote(d.song, note), { stays: true })
                    if (!ok) throw new Error("Couldn't save the note")
                  },
                }),
              )
            }
          >
            Edit note…
          </FixButton>
          <EditTagsButton fix={fix} songs={[d.song]} />
          {dismiss}
        </>
      )
      break
    case 'spellingVariant':
      actions = dismiss
      break
    case 'suspiciousSeparator':
      actions = (
        <>
          {d.joiners.map((joiner) => (
            <SplitButton key={joiner} joiner={joiner} facet={d.facet} song={d.song} fix={fix} />
          ))}
          <FixButton fix={fix} onClick={() => void fix.run(() => api.neverSplit(d.facet, d.value))}>
            Never split
          </FixButton>
          {dismiss}
        </>
      )
      break
  }
  return <Row body={<Body item={item} songs={songs} fix={fix} />} actions={actions} />
}

function Row({ body, actions }: { body: ReactNode; actions: ReactNode }) {
  return (
    <>
      <div className="crate-body">{body}</div>
      <div className="crate-actions">{actions}</div>
    </>
  )
}

/** What an item says. Fixes that are choices among its own content (the right match,
 * the spelling to keep) are here too. */
function Body({ item, songs, fix }: { item: Item; songs: Map<string, SongRow>; fix?: Fix }) {
  const d = item.detail
  switch (d.type) {
    case 'writeFailure':
      return (
        <>
          <SongLabel song={songs.get(d.song)} id={d.song} />
          <span className="small">
            Couldn't write {d.fields.map(fieldName).join(', ') || 'its Tags'}: {d.reason}
            <span className="muted"> · {date(d.attemptedAt)}</span>
          </span>
        </>
      )
    case 'song':
      return (
        <>
          <SongLabel song={songs.get(d.song)} id={d.song} />
          {item.kind === 'loose_track' && <span className="small muted">Loose track: add an Album?</span>}
        </>
      )
    case 'unimportable':
      return (
        <>
          <SongLabel song={songs.get(d.song)} id={d.song} />
          <UnimportableReason cause={d.cause} detail={d.detail} />
        </>
      )
    case 'missing':
      return (
        <>
          <SongLabel song={songs.get(d.song)} id={d.song} />
          <span className="small muted">
            Last seen {date(d.lastSeenAt)}
            {d.playlists > 0 && ` · in ${plural(d.playlists, 'Playlist')}`}
            {d.copies.length > 0 && ` · ${plural(d.copies.length, 'other copy', 'other copies')} of its Recording`}
          </span>
        </>
      )
    case 'unresolvedMatch':
      return (
        <>
          <span className="ell">
            <code className="crate-entry">{d.relPath}</code>
          </span>
          <span className="small muted">This file could be any of these Songs. Which is it?</span>
          <ul className="crate-choices">
            {d.candidates.map((id) => (
              <li key={id}>
                <SongLabel song={songs.get(id)} id={id} />
                {fix && !item.dismissed && (
                  <FixButton
                    fix={fix}
                    label={`This one: ${songs.get(id) ? songName(songs.get(id)!) : id}`}
                    onClick={() => void fix.run(() => api.pickMatch(d.relPath, id))}
                  >
                    This one
                  </FixButton>
                )}
              </li>
            ))}
          </ul>
        </>
      )
    case 'recordingSuggestion':
      return <RecordingSuggestion d={d} songs={songs} />
    case 'versionSuggestion':
      return <VersionSuggestion d={d} songs={songs} />
    case 'playlistChanged':
      return (
        <>
          <Link to={{ view: 'playlist', id: d.playlist }} className="jump">
            {d.playlistName}
          </Link>
          <span className="small muted">
            {d.relPath} changed on disk · {date(d.changedAt)}
          </span>
        </>
      )
    case 'unmatchedEntry':
      return (
        <>
          <code className="crate-entry ell">{d.entry}</code>
          <span className="small muted">Entry {d.ord + 1} of {d.relPath} matched no Song</span>
        </>
      )
    case 'byHand':
      return (
        <>
          <SongLabel song={songs.get(d.song)} id={d.song} />
          <span className="small">
            {d.note ? <span className="crate-note">{d.note}</span> : <span className="muted">No note</span>}
            <span className="muted"> · added {date(d.addedAt)}</span>
          </span>
        </>
      )
    case 'tagGap':
      return (
        <>
          <SongLabel song={songs.get(d.song)} id={d.song} />
          <span className="small">Empty: {d.fields.map(fieldName).join(', ')}</span>
        </>
      )
    case 'spellingVariant':
      return (
        <>
          <span>
            {VARIANT_FIELD[d.field]} spelled {d.spellings.length} ways
          </span>
          <ul className="crate-choices">
            {d.spellings.map((s) => (
              <li key={s.value}>
                <span className="crate-spelling">“{s.value}”</span>
                <span className="small muted">{plural(s.songs, 'Song')}</span>
                {fix && !item.dismissed && (
                  <FixButton
                    fix={fix}
                    label={`Keep “${s.value}”`}
                    onClick={() => void writeTags(fix, (allow) => tags.pickSpelling(item.subject, s.value, allow))}
                  >
                    Keep this
                  </FixButton>
                )}
              </li>
            ))}
          </ul>
        </>
      )
    case 'suspiciousSeparator':
      return (
        <>
          <SongLabel song={songs.get(d.song)} id={d.song} />
          <span className="small">
            {fieldName(d.field)}: “{d.value}” has {d.joiners.map((j) => `“${j.trim()}”`).join(', ')}, which isn't a
            Separator
          </span>
        </>
      )
  }
}

/** **Split on this**, for the whole Library or this Song only. */
function SplitButton({ joiner, facet, song, fix }: { joiner: string; facet: api.Facet; song: string; fix: Fix }) {
  const [at, setAt] = useState<{ x: number; y: number } | null>(null)
  const shown = `“${joiner.trim()}”`
  return (
    <>
      <FixButton
        fix={fix}
        onClick={() => {
          setAt(null)
          void fix.run(() => api.splitOn(facet, joiner, { type: 'library' }))
        }}
      >
        Split on {shown}
      </FixButton>
      <button
        type="button"
        className="button crate-fix"
        aria-label={`More ways to split on ${shown}`}
        disabled={fix.busy || fix.readOnly !== null}
        title={fix.readOnly ?? undefined}
        onClick={(e) => setAt({ x: e.clientX, y: e.clientY })}
      >
        …
      </button>
      {at && (
        <Menu at={at} label={`Split on ${shown}`} onClose={() => setAt(null)}>
          <MenuItem
            onSelect={() => {
              setAt(null)
              void fix.run(() => api.splitOn(facet, joiner, { type: 'library' }))
            }}
          >
            For every Song
          </MenuItem>
          <MenuItem
            onSelect={() => {
              setAt(null)
              void fix.run(() => api.splitOn(facet, joiner, { type: 'song', song }))
            }}
          >
            For this Song only
          </MenuItem>
        </Menu>
      )}
    </>
  )
}

/** Relink…, Swap in… and Remove for a Missing Song. */
function MissingFixes({
  item,
  song,
  copies,
  songs,
  fix,
  dismiss,
}: {
  item: Item
  song: string
  copies: string[]
  songs: Map<string, SongRow>
  fix: Fix
  dismiss: ReactNode
}) {
  const [at, setAt] = useState<{ x: number; y: number } | null>(null)
  const row = songs.get(song)
  const name = row ? songName(row) : 'this Song'
  async function relink() {
    const folder = row ? parentFolder(row.relPath) : ''
    const root = fix.rootFolder
    const picked = await chooseFile({
      multiple: false,
      directory: false,
      title: `Find the file for ${name}`,
      defaultPath: root ? (folder ? `${root}/${folder}` : root) : undefined,
    })
    if (typeof picked !== 'string') return
    void fix.run(() => api.relink(song, picked))
  }
  async function remove() {
    const playlists = item.detail.type === 'missing' ? item.detail.playlists : 0
    const yes = await ask(
      `Remove ${name}?`,
      `It leaves the Library${playlists ? ` and ${plural(playlists, 'Playlist')}` : ''}. Its Plays stay in Listening History.`,
      'Remove',
    )
    if (yes) void fix.run(() => api.remove([song]))
  }
  const swap = (copy: string) => {
    setAt(null)
    void fix.run(() => api.swapIn(song, copy))
  }
  return (
    <>
      <FixButton fix={fix} primary onClick={() => void relink()}>
        Relink…
      </FixButton>
      {copies.length > 0 && (
        <FixButton fix={fix} onClick={(e) => setAt({ x: e.clientX, y: e.clientY })} label="Swap in another copy…">
          Swap in…
        </FixButton>
      )}
      {at && (
        <Menu
          at={at}
          label="Swap in another copy"
          onClose={() => setAt(null)}
        >
          {copies.map((copy) => {
            const c = songs.get(copy)
            return (
              <MenuItem key={copy} onSelect={() => swap(copy)}>
                {c ? `${songName(c)} · ${c.relPath}` : copy}
              </MenuItem>
            )
          })}
        </Menu>
      )}
      <FixButton fix={fix} onClick={() => void remove()}>
        Remove
      </FixButton>
      {dismiss}
    </>
  )
}
