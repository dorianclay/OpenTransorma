import { act, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { LibraryStatus, SongRow } from '../api'
import { PlaylistOverlays } from '../playlists/Overlays'
import { closeDialog } from '../playlists/store'
import { RouterProvider } from '../router'
import { SongRowMenu } from '../browse/SongList'
import { Tabs } from '../shell/Shell'
import type { Item, ItemKind, Overview, Show } from './api'
import { CratePage } from './CratePage'
import type { DownloadProgress } from './download'
import { guessQuery } from './kinds'
import { LINK_EXPLAINED, LINK_INTRO, VERSION_EXPLAINED, VERSION_INTRO } from './linking'

const { invoke, open, listeners } = vi.hoisted(() => ({
  invoke: vi.fn(),
  open: vi.fn(),
  listeners: new Map<string, Set<(e: { payload: unknown }) => void>>(),
}))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, handler: (e: { payload: unknown }) => void) => {
    if (!listeners.has(name)) listeners.set(name, new Set())
    listeners.get(name)!.add(handler)
    return () => listeners.get(name)!.delete(handler)
  },
}))
vi.mock('@tauri-apps/plugin-dialog', () => ({ open }))

function emit(name: string, payload: unknown = null) {
  act(() => listeners.get(name)?.forEach((h) => h({ payload })))
}

const song = (id: string, over: Partial<SongRow> = {}): SongRow => ({
  id,
  relPath: `Albums/${id}.mp3`,
  title: `Song ${id}`,
  artist: 'Artist',
  album: null,
  durationMs: 200_000,
  status: 'present',
  cloudOnly: false,
  tagsState: 'read',
  ...over,
})

const SONGS = new Map(['a', 'b', 'c', 'm', 'n1', 'n2', 'n3', 'x'].map((id) => [id, song(id)]))
SONGS.set('r1', song('r1', { title: '360', artist: 'Charli xcx', relPath: 'Brat/01 360.flac', durationMs: 133_000 }))
SONGS.set('r2', song('r2', { title: '360', artist: 'Charli xcx', relPath: 'Brat Remix/360.mp3', durationMs: 134_000 }))

const item = (kind: ItemKind, subject: string, detail: Item['detail'], dismissed = false): Item => ({
  kind,
  subject,
  dismissed,
  detail,
})

/** Every item the fake backend has, by kind; dismissed ones in `dismissed`. */
let active: Partial<Record<ItemKind, Item[]>>
let dismissed: Partial<Record<ItemKind, Item[]>>
let status: LibraryStatus
let calls: [string, Record<string, unknown> | undefined][]
let notReadYetBytes: number
/** Ends the Download & read under way with this result. */
let finishDownload: (result: DownloadProgress) => void

const progress = (total: number): DownloadProgress => ({
  total,
  done: 0,
  read: 0,
  unimportable: 0,
  notRead: [],
  totalBytes: 1_900_000_000,
  doneBytes: 0,
  cancelled: false,
})

const OPEN: LibraryStatus = {
  state: 'open',
  libraryId: 'lib',
  rootFolder: '/Music',
  readOnly: null,
  divergence: null,
  activity: { kind: 'idle' },
}

const SECTIONS: [Overview['sections'][number]['section'], ItemKind[]][] = [
  ['problems', ['write_failure', 'unimportable']],
  [
    'needs_decision',
    ['missing', 'unresolved_match', 'recording_suggestion', 'version_suggestion', 'playlist_changed', 'unmatched_entry', 'by_hand'],
  ],
  ['new', ['new']],
  ['tag_gaps', ['tag_gap', 'loose_track', 'spelling_variant', 'suspicious_separator']],
  ['not_read_yet', ['not_read_yet']],
]

/** Item counts, with a total for a kind that pages (more items than listed). */
let totals: Partial<Record<ItemKind, number>>

function overview(): Overview {
  const count = (kind: ItemKind, show: Show) =>
    show === 'active' ? (totals[kind] ?? active[kind]?.length ?? 0) : (dismissed[kind]?.length ?? 0)
  const sections = SECTIONS.map(([section, kinds]) => ({
    section,
    active: kinds.reduce((n, k) => n + count(k, 'active'), 0),
    dismissed: kinds.reduce((n, k) => n + count(k, 'dismissed'), 0),
    kinds: kinds.map((kind) => ({ kind, active: count(kind, 'active'), dismissed: count(kind, 'dismissed') })),
  }))
  return {
    // As the backend counts it: unmatched entries once per Playlist.
    badge:
      sections
        .filter((s) => s.section === 'problems' || s.section === 'needs_decision')
        .reduce((n, s) => n + s.active, 0) -
      count('unmatched_entry', 'active') +
      new Set((active.unmatched_entry ?? []).map((i) => (i.detail as { playlist: string }).playlist)).size,
    dismissed: sections.reduce((n, s) => n + s.dismissed, 0),
    sections,
    notReadYetBytes,
  }
}

beforeEach(() => {
  invoke.mockReset()
  open.mockReset()
  listeners.clear()
  closeDialog()
  status = OPEN
  calls = []
  totals = {}
  notReadYetBytes = 0
  active = {
    write_failure: [
      item('write_failure', '7', {
        type: 'writeFailure',
        id: 7,
        song: 'a',
        attemptedAt: Date.UTC(2026, 0, 2),
        fields: ['GENRE'],
        reason: 'the file is locked',
      }),
    ],
    missing: [item('missing', 'm', { type: 'missing', song: 'm', lastSeenAt: 0, playlists: 2, copies: ['x'] })],
    unmatched_entry: [
      item('unmatched_entry', '1:Mix.m3u8', {
        type: 'unmatchedEntry',
        relPath: 'Mix.m3u8',
        playlist: 'p1',
        playlistName: 'Mix',
        ord: 1,
        entry: '../Old/03 Lost Song.mp3',
      }),
      item('unmatched_entry', '4:Mix.m3u8', {
        type: 'unmatchedEntry',
        relPath: 'Mix.m3u8',
        playlist: 'p1',
        playlistName: 'Mix',
        ord: 4,
        entry: 'gone.flac',
      }),
    ],
    new: ['n1', 'n2', 'n3'].map((id) => item('new', id, { type: 'song', song: id })),
  }
  dismissed = {
    loose_track: [item('loose_track', 'c', { type: 'song', song: 'c' }, true)],
  }
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    calls.push([cmd, args])
    switch (cmd) {
      case 'library_status':
        return status
      case 'crate_overview':
        return overview()
      case 'crate_items': {
        const kind = args!.kind as ItemKind
        const show = args!.show as Show
        const offset = args!.offset as number
        const all = (show === 'active' ? active : dismissed)[kind] ?? []
        const items = all.slice(offset, offset + (args!.limit as number))
        const ids = new Set(
          items.flatMap((i) => {
            const d = i.detail as Record<string, unknown>
            return [d.song, d.other, d.version, d.original, ...((d.copies as string[]) ?? []), ...((d.candidates as string[]) ?? [])].filter(
              (x): x is string => typeof x === 'string',
            )
          }),
        )
        return {
          kind,
          total: show === 'active' ? (totals[kind] ?? all.length) : all.length,
          offset,
          items,
          songs: [...ids].flatMap((id) => SONGS.get(id) ?? []),
        }
      }
      case 'search_library':
        return {
          songs: [song('found', { title: 'Lost Song', relPath: 'New/Lost Song.mp3' })],
          moreSongs: false,
          artists: { items: [], more: false },
          albums: { items: [], more: false },
          suggestion: null,
        }
      case 'crate_gap_checklist':
        return ['TITLE', 'ARTIST', 'ALBUMARTIST', 'GENRE', 'YEAR', 'COVER']
      case 'crate_retry_write':
      case 'crate_pick_spelling':
        return { saved: 1, unchanged: 0, skipped: [], conflicts: [], failed: [] }
      case 'crate_reimport_playlist':
        return { entries: 3, unresolved: [] }
      case 'lookup_suggestions':
        return { total: 0, offset: 0, items: [], songs: [] }
      case 'crate_download_size':
        return { songs: (args!.songs as string[] | null)?.length ?? active.not_read_yet?.length ?? 0, bytes: notReadYetBytes }
      case 'crate_download_and_read':
        return new Promise((resolve) => (finishDownload = resolve))
      case 'crate_accept_link':
      case 'crate_reject_link':
      case 'version_link':
      case 'version_unlink':
        return { song: args!.song, other: args!.other, removed: [] }
      case 'crate_add_by_hand':
        if (status.state === 'open' && status.readOnly) throw 'the library is open read-only'
        return (args!.songs as string[]).length
      default:
        return null
    }
  })
})

function renderCrate() {
  return render(
    <RouterProvider initial={{ view: 'crate' }}>
      <Tabs />
      <CratePage />
      <PlaylistOverlays />
    </RouterProvider>,
  )
}

const called = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a)
const section = (name: string) => screen.getByRole('region', { name })
const kindList = (name: string) => screen.getByRole('list', { name })

async function openSection(name: string) {
  const toggle = within(section(name)).getAllByRole('button', { expanded: false })[0]
  await userEvent.click(toggle)
}

describe('Housekeeping Crate', () => {
  it('badges the tab with Problems and Needs a decision only, and follows crate-changed', async () => {
    renderCrate()
    const tab = within(screen.getByRole('navigation', { name: 'Library' })).getByRole('link', { name: /Housekeeping/ })
    // 1 failed write + 1 Missing + 1 Playlist with unmatched entries; New doesn't count.
    await waitFor(() => expect(tab).toHaveTextContent('Housekeeping3'))
    active.missing = []
    emit('crate-changed')
    await waitFor(() => expect(tab).toHaveTextContent('Housekeeping2'))
    active = {}
    emit('crate-changed')
    await waitFor(() => expect(tab).toHaveTextContent(/^Housekeeping$/))
  })

  it('lists sections most urgent first with counts, the gentler ones closed', async () => {
    renderCrate()
    await screen.findByRole('region', { name: 'Problems' })
    // Suggested tags (online lookup) follows Tag gaps, with its own count.
    // Each heading's button: its title and count, and whether it is open.
    const heads = () =>
      screen.getAllByRole('heading', { level: 2 }).map((h) => {
        const open = h.querySelector('button')!.getAttribute('aria-expanded') === 'true'
        return `${open ? 'open' : 'closed'} ${h.textContent}`
      })
    await waitFor(() => expect(heads()).toContain('closed Suggested tags0'))
    expect(heads()).toEqual([
      'open Problems1',
      'open Needs a decision3',
      'closed New3',
      'closed Tag gaps0',
      'closed Suggested tags0',
      'closed Not read yet0',
    ])
    // The chevron says the same: down when open, right when closed.
    const chevrons = screen.getAllByRole('heading', { level: 2 }).map((h) => h.querySelector('svg')!.dataset.icon)
    expect(chevrons).toEqual(['collapse', 'collapse', 'expand', 'expand', 'expand', 'expand'])
    expect(await within(section('Problems')).findByText(/Couldn't write Genre: the file is locked/)).toBeInTheDocument()
    expect(within(section('New')).queryByRole('list')).not.toBeInTheDocument()
  })

  it('retries a failed write, and the item leaves at once', async () => {
    renderCrate()
    const problems = await screen.findByRole('region', { name: 'Problems' })
    await userEvent.click(await within(problems).findByRole('button', { name: 'Retry write' }))
    expect(called('crate_retry_write')).toEqual([{ failure: 7, allowDownloads: false }])
    expect(within(kindList('Failed tag writes')).queryByText('Song a')).not.toBeInTheDocument()
  })

  it('relinks a Missing Song through a file chooser in its folder, swaps in a copy, or removes it', async () => {
    renderCrate()
    const needs = await screen.findByRole('region', { name: 'Needs a decision' })
    open.mockResolvedValueOnce('/Music/Moved/m.mp3')
    await userEvent.click(await within(needs).findByRole('button', { name: 'Relink…' }))
    expect(open).toHaveBeenCalledWith(expect.objectContaining({ defaultPath: '/Music/Albums', directory: false }))
    await waitFor(() => expect(called('crate_relink')).toEqual([{ song: 'm', path: '/Music/Moved/m.mp3' }]))

    // It comes back (say the relink failed elsewhere): Swap in and Remove.
    emit('crate-changed')
    await userEvent.click(await within(needs).findByRole('button', { name: 'Swap in another copy…' }))
    await userEvent.click(screen.getByRole('menuitem', { name: /Song x/ }))
    expect(called('crate_swap_in')).toEqual([{ song: 'm', replacement: 'x' }])

    emit('crate-changed')
    await userEvent.click(await within(needs).findByRole('button', { name: 'Remove' }))
    const dialog = screen.getByRole('dialog', { name: 'Remove Song m?' })
    expect(dialog).toHaveTextContent('It leaves the library and 2 playlists. Its plays stay in listening history.')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Remove' }))
    expect(called('crate_remove')).toEqual([{ songs: ['m'] }])
  })

  it('lists unmatched playlist entries under their Playlist, with Find… and Remove entry', async () => {
    renderCrate()
    const list = await waitFor(() => kindList('Playlist entries that matched no song'))
    expect(within(list).getAllByRole('link', { name: 'Mix' })).toHaveLength(1)

    await userEvent.click(within(list).getAllByRole('button', { name: 'Find…' })[0])
    const dialog = screen.getByRole('dialog', { name: 'Find the song for this entry' })
    expect(within(dialog).getByRole('textbox')).toHaveValue('Lost Song')
    await userEvent.click(await within(dialog).findByRole('button', { name: /Lost Song/ }))
    expect(called('crate_find_entry')).toEqual([{ subject: '1:Mix.m3u8', song: 'found' }])
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
    expect(within(list).queryByText('../Old/03 Lost Song.mp3')).not.toBeInTheDocument()

    await userEvent.click(within(list).getByRole('button', { name: 'Remove entry' }))
    expect(called('crate_remove_entry')).toEqual([{ subject: '4:Mix.m3u8' }])
  })

  it('dismisses an item, and the Dismissed filter shows dismissed ones to undismiss', async () => {
    renderCrate()
    const list = await waitFor(() => kindList('Missing songs'))
    await userEvent.click(within(list).getByRole('button', { name: 'Dismiss' }))
    expect(called('crate_dismiss')).toEqual([{ kind: 'missing', subjects: ['m'] }])

    await userEvent.click(screen.getByRole('button', { name: 'Dismissed (1)' }))
    await openSection('Tag gaps')
    const loose = await waitFor(() => kindList('Loose tracks'))
    expect(called('crate_items').at(-1)).toEqual({ kind: 'loose_track', show: 'dismissed', offset: 0, limit: 50 })
    await userEvent.click(within(loose).getByRole('button', { name: 'Undismiss' }))
    expect(called('crate_undismiss')).toEqual([{ kind: 'loose_track', subjects: ['c'] }])
  })

  it('marks New Songs reviewed: a selection, or all after asking', async () => {
    renderCrate()
    await screen.findByRole('region', { name: 'New' })
    await openSection('New')
    const list = await waitFor(() => kindList('New songs'))
    const boxes = within(list).getAllByRole('checkbox', { name: 'Select' })
    await userEvent.click(boxes[0])
    await userEvent.click(boxes[2])
    const bar = screen.getByRole('toolbar', { name: '2 selected' })
    await userEvent.click(within(bar).getByRole('button', { name: 'Mark reviewed' }))
    expect(called('crate_mark_reviewed')).toEqual([{ songs: ['n1', 'n3'] }])
    expect(within(list).getAllByRole('listitem')).toHaveLength(1)

    await userEvent.click(within(list).getByRole('button', { name: 'Dismiss' }))
    expect(called('crate_dismiss')).toEqual([{ kind: 'new', subjects: ['n2'] }])

    await userEvent.click(screen.getByRole('button', { name: 'Mark all reviewed' }))
    await userEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Mark all reviewed' }))
    expect(called('crate_mark_reviewed').at(-1)).toEqual({ songs: null })
  })

  it('pages a long list', async () => {
    active.new = Array.from({ length: 120 }, (_, i) => item('new', `s${i}`, { type: 'song', song: `s${i}` }))
    renderCrate()
    await screen.findByRole('region', { name: 'New' })
    await openSection('New')
    expect(await screen.findByText('1–50 of 120')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Next' }))
    expect(await screen.findByText('51–100 of 120')).toBeInTheDocument()
    expect(called('crate_items').at(-1)).toMatchObject({ kind: 'new', offset: 50, limit: 50 })
  })

  it('shows the Crate of a read-only Library with its fixes off, saying why', async () => {
    status = { ...OPEN, readOnly: { reason: 'openElsewhere', deviceName: 'Studio Mac' } }
    renderCrate()
    expect(await screen.findByText('Fixes are off: Studio Mac has this library open for changes.')).toBeInTheDocument()
    const retry = await within(section('Problems')).findByRole('button', { name: 'Retry write' })
    expect(retry).toBeDisabled()
    expect(retry).toHaveAttribute('title', 'Fixes are off: Studio Mac has this library open for changes.')
    expect(within(section('Needs a decision')).getByRole('button', { name: 'Relink…' })).toBeDisabled()
  })

  it('picks the spelling to keep, splits or never splits a joiner, and links Recordings', async () => {
    active = {
      spelling_variant: [
        item('spelling_variant', 'artist\u001facdc', {
          type: 'spellingVariant',
          field: 'artist',
          spellings: [
            { value: 'AC/DC', songs: 12 },
            { value: 'Ac/Dc', songs: 1 },
          ],
        }),
      ],
      suspicious_separator: [
        item('suspicious_separator', 'b', {
          type: 'suspiciousSeparator',
          song: 'b',
          facet: 'artist',
          field: 'ARTIST',
          value: 'A feat. B',
          joiners: [' feat. '],
        }),
      ],
      recording_suggestion: [item('recording_suggestion', 'a+b', { type: 'recordingSuggestion', song: 'a', other: 'b', songAlbum: null, otherAlbum: null })],
    }
    renderCrate()
    await screen.findByRole('region', { name: 'Tag gaps' })
    await openSection('Tag gaps')
    await userEvent.click(await screen.findByRole('button', { name: 'Keep “AC/DC”' }))
    expect(called('crate_pick_spelling')).toEqual([{ subject: 'artist\u001facdc', spelling: 'AC/DC', allowDownloads: false }])

    await userEvent.click(screen.getByRole('button', { name: 'Split on “feat.”' }))
    expect(called('crate_split_on')).toEqual([{ facet: 'artist', joiner: ' feat. ', scope: { type: 'library' } }])
    emit('crate-changed')
    await userEvent.click(await screen.findByRole('button', { name: 'More ways to split on “feat.”' }))
    await userEvent.click(screen.getByRole('menuitem', { name: 'For this song only' }))
    expect(called('crate_split_on').at(-1)).toEqual({
      facet: 'artist',
      joiner: ' feat. ',
      scope: { type: 'song', song: 'b' },
    })
    emit('crate-changed')
    await userEvent.click(await screen.findByRole('button', { name: 'Never split' }))
    expect(called('crate_never_split')).toEqual([{ facet: 'artist', value: 'A feat. B' }])

    await userEvent.click(within(section('Needs a decision')).getByRole('button', { name: 'Accept link' }))
    expect(called('crate_accept_link')).toEqual([{ song: 'a', other: 'b' }])
  })

  it('shows both Songs of a Recording suggestion with their Albums and lengths, and explains linking', async () => {
    active = {
      recording_suggestion: [
        item('recording_suggestion', 'r1+r2', {
          type: 'recordingSuggestion',
          song: 'r1',
          other: 'r2',
          songAlbum: { title: 'Brat', albumArtist: 'Charli xcx' },
          otherAlbum: null,
        }),
      ],
    }
    renderCrate()
    const kind = await screen.findByRole('region', { name: /Same recording\?/ })
    expect(within(kind).getByText(LINK_INTRO)).toBeInTheDocument()

    const sides = await within(kind).findAllByRole('group', { name: '360' })
    expect(sides).toHaveLength(2)
    const [a, b] = sides
    expect(within(a).getByRole('link', { name: '360' })).toHaveAttribute('href', '#/song/r1')
    expect(within(a).getByRole('link', { name: 'Brat' })).toHaveAttribute('href', '#/album/Charli%20xcx/Brat')
    expect(within(a).getByRole('link', { name: 'Charli xcx' })).toHaveAttribute('href', '#/artist/Charli%20xcx')
    expect(within(a).getByText('2:13')).toBeInTheDocument()
    // Same Titles: the file names tell them apart.
    expect(within(a).getByText('01 360.flac')).toBeInTheDocument()
    expect(within(b).getByText('on no album')).toBeInTheDocument()
    expect(within(b).getByText('2:14')).toBeInTheDocument()
    expect(within(b).getByText('360.mp3')).toBeInTheDocument()

    // The disclosure says what Accept and Reject do.
    const more = within(kind).getByText('What does linking do?')
    await userEvent.click(more)
    for (const line of LINK_EXPLAINED) expect(within(kind).getByText(line)).toBeVisible()
    expect(within(kind).getByText(/Nothing in either file changes/)).toBeInTheDocument()
    expect(within(kind).getByText(/isn’t suggested again/)).toBeInTheDocument()
    expect(within(kind).getByText(/Undo, on the message that appears after either choice/)).toBeInTheDocument()
    expect(within(kind).queryByText(/can.t be undone/)).toBeNull()

    await userEvent.click(within(kind).getByRole('button', { name: 'Reject link' }))
    expect(called('crate_reject_link')).toEqual([{ song: 'r1', other: 'r2' }])
  })

  it('undoes an Accept link or Reject link from its toast', async () => {
    const pair = item('recording_suggestion', 'r1+r2', {
      type: 'recordingSuggestion',
      song: 'r1',
      other: 'r2',
      songAlbum: null,
      otherAlbum: null,
    })
    active = { recording_suggestion: [pair] }
    renderCrate()
    const kind = await screen.findByRole('region', { name: /Same recording\?/ })
    await within(kind).findAllByRole('group', { name: '360' })

    await userEvent.click(within(kind).getByRole('button', { name: 'Accept link' }))
    const accepted = await screen.findByText('Linked “360” and “360” as one recording')
    expect(within(kind).queryByRole('button', { name: 'Accept link' })).toBeNull()
    await userEvent.click(within(accepted.parentElement!).getByRole('button', { name: 'Undo' }))
    expect(called('recording_undo')).toEqual([{ undo: { song: 'r1', other: 'r2', removed: [] } }])

    // The suggestion comes back when the Crate reads again.
    emit('crate-changed')
    await userEvent.click(await within(kind).findByRole('button', { name: 'Reject link' }))
    const rejected = await screen.findByText('Marked “360” and “360” as different recordings')
    await userEvent.click(within(rejected.parentElement!).getByRole('button', { name: 'Undo' }))
    expect(called('recording_undo')).toHaveLength(2)
  })

  it('shows a version suggestion with its label, explains version links, and undoes a decision', async () => {
    active = {
      version_suggestion: [
        item('version_suggestion', 'r1+r2', {
          type: 'versionSuggestion',
          version: 'r2',
          original: 'r1',
          label: 'A. G. Cook Remix',
          versionAlbum: null,
          originalAlbum: { title: 'Brat', albumArtist: 'Charli xcx' },
        }),
      ],
    }
    renderCrate()
    const kind = await screen.findByRole('region', { name: /Version links/ })
    expect(within(section('Needs a decision')).getByRole('region', { name: /Version links/ })).toBe(kind)
    expect(within(kind).getByText(VERSION_INTRO)).toBeInTheDocument()
    const [version, original] = await within(kind).findAllByRole('group', { name: '360' })
    expect(within(version).getByText('Version: A. G. Cook Remix')).toBeInTheDocument()
    expect(within(original).getByText('Original')).toBeInTheDocument()
    expect(within(original).getByRole('link', { name: 'Brat' })).toBeInTheDocument()

    await userEvent.click(within(kind).getByText('What does a version link do?'))
    for (const line of VERSION_EXPLAINED) expect(within(kind).getByText(line)).toBeVisible()
    expect(within(kind).getByText(/Plays, Swap in and recording grouping are unaffected/)).toBeInTheDocument()
    expect(within(kind).getByText(/“Other versions”/)).toBeInTheDocument()

    await userEvent.click(within(kind).getByRole('button', { name: 'Accept link' }))
    expect(called('version_link')).toEqual([{ song: 'r2', other: 'r1' }])
    const toast = await screen.findByText('Linked “360” as a version of “360”')
    await userEvent.click(within(toast.parentElement!).getByRole('button', { name: 'Undo' }))
    expect(called('version_undo')).toEqual([{ undo: { song: 'r2', other: 'r1', removed: [] } }])

    emit('crate-changed')
    await userEvent.click(await within(kind).findByRole('button', { name: 'Reject link' }))
    expect(called('version_unlink')).toEqual([{ song: 'r2', other: 'r1' }])
    expect(await screen.findByText('Marked “360” as not a version of “360”')).toBeInTheDocument()
  })

  it('shows no file names when the Titles differ', async () => {
    active = {
      recording_suggestion: [
        item('recording_suggestion', 'a+b', { type: 'recordingSuggestion', song: 'a', other: 'b', songAlbum: null, otherAlbum: null }),
      ],
    }
    renderCrate()
    const kind = await screen.findByRole('region', { name: /Same recording\?/ })
    await within(kind).findByRole('group', { name: 'Song a' })
    expect(within(kind).queryByText('a.mp3')).toBeNull()
  })

  it('re-imports a changed playlist file after asking, or keeps mine; picks the right match', async () => {
    active = {
      playlist_changed: [
        item('playlist_changed', 'Mix.m3u8', {
          type: 'playlistChanged',
          relPath: 'Mix.m3u8',
          playlist: 'p1',
          playlistName: 'Mix',
          changedAt: 0,
        }),
      ],
      unresolved_match: [
        item('unresolved_match', 'x.mp3', { type: 'unresolvedMatch', relPath: 'x.mp3', size: 1, mtime: 1, candidates: ['a', 'b'] }),
      ],
    }
    renderCrate()
    const needs = await screen.findByRole('region', { name: 'Needs a decision' })
    await userEvent.click(await within(needs).findByRole('button', { name: 'Re-import' }))
    await userEvent.click(within(screen.getByRole('dialog', { name: 'Re-import Mix?' })).getByRole('button', { name: 'Re-import' }))
    expect(called('crate_reimport_playlist')).toEqual([{ relPath: 'Mix.m3u8' }])
    emit('crate-changed')
    await userEvent.click(await within(needs).findByRole('button', { name: 'Keep mine' }))
    expect(called('crate_keep_my_playlist')).toEqual([{ relPath: 'Mix.m3u8' }])

    await userEvent.click(within(needs).getByRole('button', { name: 'This one: Song b' }))
    expect(called('crate_pick_match')).toEqual([{ relPath: 'x.mp3', song: 'b' }])
  })

  it('edits the tag-gap checklist', async () => {
    renderCrate()
    await screen.findByRole('region', { name: 'Tag gaps' })
    await userEvent.click(screen.getByRole('button', { name: 'Checklist…' }))
    const dialog = await screen.findByRole('dialog', { name: 'Tag gap checklist' })
    await userEvent.click(within(dialog).getByRole('checkbox', { name: 'Style' }))
    await userEvent.click(within(dialog).getByRole('checkbox', { name: /Cover art/ }))
    await userEvent.type(within(dialog).getByRole('textbox', { name: 'Another field' }), 'mood{Enter}')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
    expect(called('crate_set_gap_checklist')).toEqual([
      { fields: ['TITLE', 'ARTIST', 'ALBUMARTIST', 'GENRE', 'YEAR', 'STYLE', 'MOOD'] },
    ])
  })

  it('downloads and reads every Not read yet Song after confirming the size, with progress and Cancel', async () => {
    active = {
      not_read_yet: ['c', 'x'].map((id) => item('not_read_yet', id, { type: 'song', song: id })),
    }
    notReadYetBytes = 1_900_000_000
    renderCrate()
    await screen.findByRole('region', { name: 'Not read yet' })
    await openSection('Not read yet')
    expect(screen.getByText(/2 files \(1\.9 GB\) only in the cloud/)).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Download & read all…' }))
    expect(called('crate_download_size')).toEqual([{ songs: null }])
    const dialog = await screen.findByRole('dialog', { name: 'Download & read 2 songs?' })
    expect(dialog).toHaveTextContent('2 files (1.9 GB) will be downloaded from the cloud')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Download & read' }))
    expect(called('crate_download_and_read')).toEqual([{ songs: null }])
    expect(await screen.findByText(/Downloading & reading 1 of 2/)).toBeInTheDocument()

    // The first Song is read: it leaves the section, and the line moves on.
    active.not_read_yet = active.not_read_yet!.slice(1)
    emit('download-progress', { ...progress(2), done: 1, read: 1, doneBytes: 950_000_000 })
    emit('crate-changed')
    expect(await screen.findByText(/Downloading & reading 2 of 2 · 950 MB of 1\.9 GB/)).toBeInTheDocument()
    await waitFor(() => expect(within(kindList('Cloud-only files not read yet')).getAllByRole('listitem')).toHaveLength(1))

    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    expect(called('crate_cancel_download')).toHaveLength(1)
    expect(screen.getByRole('button', { name: 'Cancelling…' })).toBeDisabled()
    await act(async () => finishDownload({ ...progress(2), done: 1, read: 1, cancelled: true }))
    expect(await screen.findByText('Read 1 song · cancelled with 1 to go')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'OK' }))
    expect(screen.queryByText(/Read 1 song/)).not.toBeInTheDocument()
  })

  it('downloads and reads the selected Songs, and reports those it could not read', async () => {
    active = {
      not_read_yet: ['c', 'x'].map((id) => item('not_read_yet', id, { type: 'song', song: id })),
    }
    renderCrate()
    await screen.findByRole('region', { name: 'Not read yet' })
    await openSection('Not read yet')
    const list = await waitFor(() => kindList('Cloud-only files not read yet'))
    await userEvent.click(within(list).getAllByRole('checkbox', { name: 'Select' })[1])
    await userEvent.click(within(screen.getByRole('toolbar', { name: '1 selected' })).getByRole('button', { name: 'Download & read…' }))
    expect(called('crate_download_size')).toEqual([{ songs: ['x'] }])
    await userEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Download & read' }))
    expect(called('crate_download_and_read')).toEqual([{ songs: ['x'] }])
    await act(async () =>
      finishDownload({
        ...progress(1),
        done: 1,
        notRead: [{ song: 'x', relPath: 'x.flac', result: { type: 'notRead', reason: 'The network connection was lost' } }],
      }),
    )
    expect(await screen.findByText('Read 0 songs · 1 not read: The network connection was lost')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'OK' }))
  })

  it('offers no Download & read in a read-only Library', async () => {
    status = { ...OPEN, readOnly: { reason: 'leaseLost', deviceName: 'Studio Mac' } }
    active = { not_read_yet: [item('not_read_yet', 'c', { type: 'song', song: 'c' })] }
    renderCrate()
    await screen.findByRole('region', { name: 'Not read yet' })
    await openSection('Not read yet')
    expect(await screen.findByRole('button', { name: 'Download & read all…' })).toBeDisabled()
  })

  it('guesses what an unmatched entry names', () => {
    expect(guessQuery('../Old/03 Lost Song.mp3')).toBe('Lost Song')
    expect(guessQuery('C:\\Music\\Artist - Title.flac')).toBe('Artist - Title')
    expect(guessQuery('http://radio/stream')).toBe('stream')
  })

  it('lists Songs added by hand with their note: Done, Edit note…, Dismiss', async () => {
    active = {
      by_hand: [
        item('by_hand', 'a', { type: 'byHand', song: 'a', note: 'wrong year', addedAt: 0 }),
        item('by_hand', 'b', { type: 'byHand', song: 'b', note: '', addedAt: 0 }),
        item('by_hand', 'c', { type: 'byHand', song: 'c', note: '', addedAt: 0 }),
      ],
    }
    renderCrate()
    const tab = within(screen.getByRole('navigation', { name: 'Library' })).getByRole('link', { name: /Housekeeping/ })
    await waitFor(() => expect(tab).toHaveTextContent('Housekeeping3'))
    const list = await waitFor(() => kindList('Added by you'))
    const rows = within(list).getAllByRole('listitem')
    expect(rows[0]).toHaveTextContent('wrong year')
    expect(rows[1]).toHaveTextContent('No note')

    await userEvent.click(within(rows[1]).getByRole('button', { name: 'Edit note…' }))
    const dialog = screen.getByRole('dialog', { name: 'Edit note' })
    await userEvent.type(within(dialog).getByRole('textbox'), 'find a better rip')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
    expect(called('crate_set_note')).toEqual([{ song: 'b', note: 'find a better rip' }])

    await userEvent.click(within(rows[0]).getByRole('button', { name: 'Done' }))
    expect(called('crate_done')).toEqual([{ songs: ['a'] }])
    expect(within(list).getAllByRole('listitem')).toHaveLength(2)

    for (const box of within(list).getAllByRole('checkbox', { name: 'Select' })) await userEvent.click(box)
    await userEvent.click(within(screen.getByRole('toolbar', { name: '2 selected' })).getByRole('button', { name: 'Done' }))
    expect(called('crate_done').at(-1)).toEqual({ songs: ['b', 'c'] })
  })

  it('adds Songs to the Crate from a row menu, with an optional note', async () => {
    render(
      <RouterProvider>
        <SongRowMenu menu={{ songs: ['a', 'b'], at: { x: 0, y: 0 } }} onClose={() => {}} />
        <PlaylistOverlays />
      </RouterProvider>,
    )
    await userEvent.click(screen.getByRole('menuitem', { name: 'Add to housekeeping crate…' }))
    const dialog = screen.getByRole('dialog', { name: 'Add 2 songs to housekeeping crate' })
    await userEvent.type(within(dialog).getByRole('textbox', { name: 'Note (optional)' }), 'wrong year{Enter}')
    expect(called('crate_add_by_hand')).toEqual([{ songs: ['a', 'b'], note: 'wrong year' }])
    expect(await screen.findByText('Added 2 songs to the housekeeping crate')).toBeInTheDocument()
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  })

  it('says why adding to the Crate is refused in a read-only Library', async () => {
    status = { ...OPEN, readOnly: { reason: 'leaseLost', deviceName: 'Studio Mac' } }
    render(
      <RouterProvider>
        <SongRowMenu menu={{ songs: ['a'], at: { x: 0, y: 0 } }} onClose={() => {}} />
        <PlaylistOverlays />
      </RouterProvider>,
    )
    await userEvent.click(screen.getByRole('menuitem', { name: 'Add to housekeeping crate…' }))
    const dialog = screen.getByRole('dialog', { name: 'Add to housekeeping crate' })
    await userEvent.click(within(dialog).getByRole('button', { name: 'Add' }))
    expect(await within(dialog).findByRole('alert')).toHaveTextContent('the library is open read-only')
  })
})
