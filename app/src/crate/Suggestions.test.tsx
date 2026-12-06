import { act, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { LibraryStatus, SongRow } from '../api'
import type { LookupStatus, Suggestion, SuggestionPage } from '../lookup/api'
import { PlaylistOverlays } from '../playlists/Overlays'
import { closeDialog } from '../playlists/store'
import { RouterProvider } from '../router'
import type { EditorView, SaveSummary } from '../tags/api'
import type { Overview } from './api'
import { CratePage } from './CratePage'
import { groupSuggestions } from './suggested'
import { SuggestedTags } from './Suggestions'

const { invoke, listeners } = vi.hoisted(() => ({
  invoke: vi.fn(),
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
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }))

URL.createObjectURL = vi.fn(() => 'blob:cover')

function emit(name: string, payload: unknown = null) {
  act(() => listeners.get(name)?.forEach((h) => h({ payload })))
}

const song = (id: string, over: Partial<SongRow> = {}): SongRow => ({
  id,
  relPath: `Albums/Blue/${id}.flac`,
  title: `Song ${id}`,
  artist: 'Joni',
  album: 'Blue',
  durationMs: 200_000,
  status: 'present',
  cloudOnly: false,
  tagsState: 'read',
  ...over,
})

const SONGS: SongRow[] = [song('a'), song('b'), song('c', { album: null, relPath: 'Loose/c.mp3', title: 'Loose one' })]

let nextId = 1
const suggestion = (s: string, field: Suggestion['field'], current: string[], suggested: string[], over: Partial<Suggestion> = {}): Suggestion => ({
  id: nextId++,
  song: s,
  field,
  current,
  suggested,
  source: 'musicBrainz',
  releaseId: 'mb-blue',
  releaseTitle: 'Blue (1971)',
  confidence: 0.93,
  mediaType: null,
  foundAt: 0,
  ...over,
})

let items: Suggestion[]
let lookup: LookupStatus
let view: Pick<EditorView, 'cloudOnly' | 'cloudOnlyBytes'>
let saves: SaveSummary[]
let calls: [string, Record<string, unknown> | undefined][]
let library: LibraryStatus
let refuse: string | null

const SAVED: SaveSummary = { saved: 1, unchanged: 0, skipped: [], conflicts: [], failed: [] }

/** As the backend pages them: by Song path, then field. */
function page(offset: number, limit: number): SuggestionPage {
  const order = (i: Suggestion) => SONGS.findIndex((s) => s.id === i.song)
  const shown = [...items].sort((x, y) => order(x) - order(y)).slice(offset, offset + limit)
  return { total: items.length, offset, items: shown, songs: SONGS.filter((s) => shown.some((i) => i.song === s.id)) }
}

beforeEach(() => {
  invoke.mockReset()
  listeners.clear()
  closeDialog()
  nextId = 1
  items = [
    suggestion('a', 'DATE', [], ['1971']),
    suggestion('a', 'GENRE', [], ['Folk', 'Rock'], { source: 'discogs', releaseId: 'dg-1', releaseTitle: 'Blue' }),
    suggestion('a', 'COVER', [], ['sha-blue'], { source: 'coverArtArchive', mediaType: 'image/jpeg' }),
    suggestion('b', 'TITLE', ['b'], ['California']),
    suggestion('b', 'DATE', [], ['1971']),
    suggestion('c', 'ARTIST', [], ['Someone']),
  ]
  lookup = { activity: 'idle', queued: 0, discogsRefused: false, progress: { checked: 40, due: 0 } }
  view = { cloudOnly: 0, cloudOnlyBytes: 0 }
  saves = []
  calls = []
  refuse = null
  library = {
    state: 'open',
    libraryId: 'lib',
    rootFolder: '/Music',
    readOnly: null,
    divergence: null,
    activity: { kind: 'idle' },
  }
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    calls.push([cmd, args])
    switch (cmd) {
      case 'lookup_suggestions':
        return page(args!.offset as number, args!.limit as number)
      case 'lookup_status':
        return lookup
      case 'lookup_suggestion_cover':
        return new Uint8Array([1, 2, 3]).buffer
      case 'lookup_accept': {
        const ids = args!.ids as number[]
        const bySong = new Map<string, { request: { songs: string[]; changes: unknown[] }; cover: unknown }>()
        for (const s of items.filter((i) => ids.includes(i.id))) {
          const edit = bySong.get(s.song) ?? { request: { songs: [s.song], changes: [] }, cover: null }
          if (s.field === 'COVER') edit.cover = { op: 'pasted', data: 'AQID' }
          else edit.request.changes.push({ op: 'set', field: s.field, values: s.suggested, shown: s.current })
          bySong.set(s.song, edit)
        }
        return [...bySong.values()]
      }
      case 'lookup_dismiss': {
        const ids = args!.ids as number[]
        items = items.filter((i) => !ids.includes(i.id))
        return ids.length
      }
      case 'lookup_songs':
        return { queued: (args!.songs as string[]).length, enabled: true }
      case 'tags_editor_view':
        return { songs: [], fields: [], separators: [], ...view }
      case 'tags_save':
        if (refuse) throw refuse
        return saves.shift() ?? SAVED
      case 'tags_undo':
        return SAVED
      case 'library_status':
        return library
      case 'crate_overview':
        return {
          badge: 0,
          dismissed: 0,
          notReadYetBytes: 0,
          sections: [
            { section: 'tag_gaps', active: 2, dismissed: 0, kinds: [] },
            { section: 'not_read_yet', active: 0, dismissed: 0, kinds: [] },
          ],
        } satisfies Overview
      default:
        return null
    }
  })
})

const called = (cmd: string) => calls.filter(([c]) => c === cmd).map(([, a]) => a)

function renderGroup(readOnly: string | null = null) {
  return render(
    <RouterProvider initial={{ view: 'crate' }}>
      <SuggestedTags readOnly={readOnly} />
      <PlaylistOverlays />
    </RouterProvider>,
  )
}

const fields = (name: string) => screen.getByRole('table', { name: `Suggestions for ${name}` })

describe('Suggested tags in the Housekeeping Crate', () => {
  it('follows Tag gaps with its own count, outside the badge', async () => {
    render(
      <RouterProvider initial={{ view: 'crate' }}>
        <CratePage />
      </RouterProvider>,
    )
    await waitFor(() =>
      expect(screen.getAllByRole('heading', { level: 2 }).map((h) => h.textContent)).toEqual([
        '▸Tag gaps2',
        '▸Suggested tags6',
        '▸Not read yet0',
      ]),
    )
    // Not in the badge's count.
    expect(screen.getByText(/^0 items need a decision or a fix/)).toBeInTheDocument()
  })

  it('shows each field now and suggested, with its source and release, by Album', async () => {
    renderGroup()
    const album = await screen.findByRole('region', { name: 'Album Blue' })
    expect(within(album).getByRole('heading', { name: 'Blue' })).toBeInTheDocument()
    expect(album).toHaveTextContent('From MusicBrainz: Blue (1971) · Discogs: Blue · Cover Art Archive: Blue (1971)')
    await within(fields('Song a')).findByRole('button', { name: 'Show the suggested cover for Song a larger' })
    const a = within(fields('Song a')).getAllByRole('row').slice(1)
    expect(a.map((r) => [...r.querySelectorAll('th, td')].slice(0, 4).map((c) => c.textContent))).toEqual([
      ['Year', 'empty', '→ 1971', 'MusicBrainz · Blue (1971)'],
      ['Genre', 'empty', '→ Folk; Rock', 'Discogs · Blue'],
      ['Cover', 'none', '→ ', 'Cover Art Archive · Blue (1971)'],
    ])
    expect(within(fields('Song b')).getByRole('row', { name: /Title/ })).toHaveTextContent('b→ California')
    // A Song on no Album is a group of its own.
    expect(screen.getByRole('region', { name: 'Loose one' })).toHaveTextContent('On no Album')
    expect(screen.getByText('Online lookup: Up to date: 40 Songs checked.')).toBeInTheDocument()
  })

  it('previews the suggested cover, larger on click', async () => {
    renderGroup()
    const thumb = await screen.findByRole('button', { name: 'Show the suggested cover for Song a larger' })
    await userEvent.click(thumb)
    const dialog = screen.getByRole('dialog', { name: 'Suggested cover' })
    expect(within(dialog).getByRole('img', { name: 'Suggested cover for Song a' })).toHaveAttribute('src', 'blob:cover')
    expect(dialog).toHaveTextContent('Cover Art Archive · Blue (1971)')
  })

  it("accepts one field through the tag editor's save, with Undo, and asks for the Song's others again", async () => {
    renderGroup()
    await userEvent.click(await screen.findByRole('button', { name: 'Accept Genre for Song a' }))
    await waitFor(() => expect(called('tags_save')).toHaveLength(1))
    expect(called('lookup_accept')).toEqual([{ ids: [2] }])
    expect(called('tags_editor_view')).toEqual([{ songs: ['a'] }])
    expect(called('tags_save')[0]).toEqual({
      request: {
        songs: ['a'],
        changes: [{ op: 'set', field: 'GENRE', values: ['Folk', 'Rock'], shown: [] }],
        allowDownloads: false,
        resolutions: [],
      },
      cover: null,
      continues: false,
    })
    // Song a's Year and cover are hidden once its file changes: looked up again.
    await waitFor(() => expect(called('lookup_songs')).toEqual([{ songs: ['a'] }]))
    const toast = await screen.findByText('1 saved')
    await userEvent.click(within(toast.parentElement!).getByRole('button', { name: 'Undo' }))
    await waitFor(() => expect(called('tags_undo')).toHaveLength(1))
  })

  it("accepts all for an Album as one edit: each Song's changes, the cover pasted", async () => {
    renderGroup()
    await userEvent.click(await screen.findByRole('button', { name: 'Accept all for the Album Blue' }))
    await waitFor(() => expect(called('tags_save')).toHaveLength(2))
    expect(called('lookup_accept')).toEqual([{ ids: [1, 2, 3, 4, 5] }])
    const [first, second] = called('tags_save')
    expect(first).toMatchObject({
      request: { songs: ['a'], changes: [{ field: 'DATE' }, { field: 'GENRE' }] },
      cover: { op: 'pasted', data: 'AQID' },
      continues: false,
    })
    // Joined to the first save, so one Undo puts both back.
    expect(second).toMatchObject({
      request: { songs: ['b'], changes: [{ field: 'TITLE', values: ['California'], shown: ['b'] }, { field: 'DATE' }] },
      cover: null,
      continues: true,
    })
    expect(await screen.findByText('2 saved')).toBeInTheDocument()
    // Nothing left un-accepted for those Songs: nothing to look up again.
    expect(called('lookup_songs')).toEqual([])
  })

  it('accepts all for one Song', async () => {
    renderGroup()
    await userEvent.click(await screen.findByRole('button', { name: 'Accept all for Song b' }))
    await waitFor(() => expect(called('tags_save')).toHaveLength(1))
    expect(called('lookup_accept')).toEqual([{ ids: [4, 5] }])
  })

  it('asks before downloading cloud-only files, as the tag editor does', async () => {
    view = { cloudOnly: 1, cloudOnlyBytes: 4_000_000 }
    renderGroup()
    await userEvent.click(await screen.findByRole('button', { name: 'Accept Year for Song a' }))
    const dialog = await screen.findByRole('dialog', { name: 'Download cloud-only files?' })
    expect(dialog).toHaveTextContent('1 file (4.0 MB) will be downloaded and re-uploaded.')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Download and save' }))
    await waitFor(() => expect(called('tags_save')).toHaveLength(1))
    expect(called('tags_save')[0]).toMatchObject({ request: { allowDownloads: true } })
  })

  it('writes nothing when the cloud question is answered Back', async () => {
    view = { cloudOnly: 2, cloudOnlyBytes: 1000 }
    renderGroup()
    await userEvent.click(await screen.findByRole('button', { name: 'Accept Year for Song a' }))
    await userEvent.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Back' }))
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
    expect(called('tags_save')).toEqual([])
  })

  it('asks which value wins when the file changed meanwhile, then saves as a follow-up', async () => {
    saves = [
      {
        saved: 0,
        unchanged: 0,
        skipped: [],
        failed: [],
        conflicts: [
          {
            song: 'b',
            relPath: 'Albums/Blue/b.flac',
            title: null,
            result: { kind: 'conflict', conflicts: [{ field: 'TITLE', onDisk: ['River'], shown: ['b'], mine: ['California'] }] },
          },
        ],
      },
    ]
    renderGroup()
    await userEvent.click(await screen.findByRole('button', { name: 'Accept Title for Song b' }))
    const dialog = await screen.findByRole('dialog', { name: 'Changed on disk' })
    expect(dialog).toHaveTextContent("The file's: River")
    await userEvent.click(within(dialog).getByRole('radio', { name: "The file's: River" }))
    await userEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(called('tags_save')).toHaveLength(2))
    expect(called('tags_save')[1]).toMatchObject({
      request: { songs: ['b'], resolutions: [{ song: 'b', field: 'TITLE', keep: 'theirs' }] },
      continues: true,
    })
  })

  it('shows why a save was refused', async () => {
    refuse = 'the Library is open read-only'
    renderGroup()
    await userEvent.click(await screen.findByRole('button', { name: 'Accept Year for Song a' }))
    expect(await screen.findByRole('alert')).toHaveTextContent("Couldn't accept: the Library is open read-only")
  })

  it('dismisses a field, a Song or an Album, and reads them again when they change', async () => {
    renderGroup()
    await userEvent.click(await screen.findByRole('button', { name: 'Dismiss Year for Song a' }))
    expect(called('lookup_dismiss')).toEqual([{ ids: [1] }])
    await waitFor(() => expect(within(fields('Song a')).queryByRole('row', { name: /Year/ })).not.toBeInTheDocument())

    await userEvent.click(screen.getByRole('button', { name: 'Dismiss all for Song b' }))
    expect(called('lookup_dismiss').at(-1)).toEqual({ ids: [4, 5] })
    await waitFor(() => expect(screen.queryByRole('table', { name: 'Suggestions for Song b' })).not.toBeInTheDocument())

    // Lookup found something new.
    items.push(suggestion('b', 'GENRE', [], ['Folk']))
    emit('lookup-suggestions-changed')
    expect(await within(await screen.findByRole('table', { name: 'Suggestions for Song b' })).findByText('Folk')).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: 'Dismiss all for the Album Blue' }))
    expect(called('lookup_dismiss').at(-1)).toEqual({ ids: [2, 3, 7] })

    // A save elsewhere changed the file: its suggestions are hidden.
    expect(await screen.findByRole('table', { name: 'Suggestions for Loose one' })).toBeInTheDocument()
    items = items.filter((i) => i.song !== 'c')
    emit('songs-changed', { songs: ['c'], covers: [] })
    await waitFor(() => expect(screen.queryByRole('table', { name: 'Suggestions for Loose one' })).not.toBeInTheDocument())
    expect(await screen.findByText('No suggestions.')).toBeInTheDocument()
  })

  it('says lookup is off, with a way to Settings', async () => {
    lookup = { ...lookup, activity: 'off' }
    renderGroup()
    const line = await screen.findByText(/Looking up missing Tags and covers online is off/)
    expect(within(line).getByRole('link', { name: 'Turn it on in Settings' })).toBeInTheDocument()
    lookup = { ...lookup, activity: 'working', progress: { checked: 3, due: 9 } }
    emit('lookup-status', lookup)
    expect(await screen.findByText('Online lookup: Looking up… 9 Songs still to check.')).toBeInTheDocument()
  })

  it('shows a read-only Library its suggestions with the fixes off, saying why', async () => {
    renderGroup('the Library is open read-only')
    const accept = await screen.findByRole('button', { name: 'Accept Year for Song a' })
    expect(accept).toBeDisabled()
    expect(accept).toHaveAttribute('title', 'the Library is open read-only')
    expect(screen.getByRole('button', { name: 'Dismiss all for the Album Blue' })).toBeDisabled()
    expect(screen.getByText(/Accepting and dismissing are off: the Library is open read-only/)).toBeInTheDocument()
  })
})

describe('groupSuggestions', () => {
  it("groups consecutive Songs of an Album, and leaves a cut-short last Song for the next read", () => {
    nextId = 1
    const all = [
      suggestion('a', 'DATE', [], ['1971']),
      suggestion('b', 'DATE', [], ['1971']),
      suggestion('c', 'ARTIST', [], ['X']),
      suggestion('d', 'DATE', [], ['2001']),
    ]
    const songs = [...SONGS, song('d', { album: 'blue ' })]
    const groups = groupSuggestions({ total: 6, offset: 0, items: all, songs })
    // d may have more suggestions on the server than this page holds.
    expect(groups.map((g) => [g.album, g.songs.map((s) => s.id)])).toEqual([
      ['Blue', ['a', 'b']],
      [null, ['c']],
    ])
    const whole = groupSuggestions({ total: 4, offset: 0, items: all, songs })
    expect(whole.map((g) => g.songs.map((s) => s.id))).toEqual([['a', 'b'], ['c'], ['d']])
  })
})
