import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { SongRowMenu } from '../browse/SongList'
import { PlaylistOverlays } from '../playlists/Overlays'
import { closeDialog } from '../playlists/store'
import { RouterProvider } from '../router'
import type { Completion, EditorField, EditorView, SaveSummary } from './api'
import { filesAndSize, summaryText } from './api'
import { TagEditor } from './TagEditor'

const { invoke, open } = vi.hoisted(() => ({ invoke: vi.fn(), open: vi.fn() }))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => {} }))
vi.mock('@tauri-apps/plugin-dialog', () => ({ open }))

const field = (name: string, over: Partial<EditorField> = {}): EditorField => ({
  field: name,
  common: true,
  multi: false,
  values: [],
  raw: [],
  allValues: [],
  completes: false,
  ...over,
})

const song = (id: string, over = {}) => ({ id, relPath: `${id}.mp3`, title: id, cloudOnly: false, blocked: null, ...over })

const VIEW: EditorView = {
  songs: [song('a'), song('b')],
  fields: [
    field('TITLE', { values: null, raw: null, allValues: ['One', 'Two'] }),
    field('ARTIST', { multi: true, values: null, raw: null, allValues: ['Charli xcx', 'Billie Eilish'] }),
    field('ALBUM', { values: ['Brat'], raw: ['Brat'], allValues: ['Brat'] }),
    field('ALBUMARTIST', { multi: true }),
    field('COMPILATION'),
    field('CATALOGNUMBER', { common: false, values: ['CAT-1'], raw: ['CAT-1'], allValues: ['CAT-1'] }),
  ],
  cloudOnly: 0,
  cloudOnlyBytes: 0,
  separators: [],
}

const SAVED: SaveSummary = { saved: 2, unchanged: 0, skipped: [], conflicts: [], failed: [] }

let view: EditorView
let saves: SaveSummary[]
type CompletionArgs = { field: string; typed: string; limit: number; latestOnly: boolean }
let completions: (args: CompletionArgs) => Completion[] | null

beforeEach(() => {
  view = VIEW
  saves = [SAVED]
  invoke.mockReset()
  open.mockReset()
  completions = () => []
  invoke.mockImplementation(async (cmd: string, args?: unknown) => {
    switch (cmd) {
      case 'tags_editor_view':
        return view
      case 'tags_save':
        return saves.shift() ?? SAVED
      case 'tags_undo':
        return { ...SAVED, saved: 2 }
      case 'song_artwork':
        return new ArrayBuffer(0)
      case 'tags_never_split':
        return true
      case 'tags_set_song_separators':
        return null
      case 'tags_completions':
        return completions(args as CompletionArgs)
      default:
        throw new Error(`unexpected command ${cmd}`)
    }
  })
  act(() => closeDialog())
})

const calls = (cmd: string) => invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args)

function renderEditor(props: { songs?: string[]; album?: boolean } = {}) {
  const close = vi.fn()
  render(
    <>
      <TagEditor songs={props.songs ?? ['a', 'b']} album={props.album} close={close} />
      <PlaylistOverlays />
    </>,
  )
  return close
}

describe('the tag editor', () => {
  it('shows ‹keep› where Songs differ and saves only the fields typed over', async () => {
    const close = renderEditor()
    const dialog = await screen.findByRole('dialog', { name: 'Edit tags · 2 Songs' })
    expect(within(dialog).getByLabelText('Title')).toHaveAttribute('placeholder', '‹keep›')
    expect(within(dialog).getByLabelText('Album')).toHaveValue('Brat')

    await userEvent.clear(within(dialog).getByLabelText('Album'))
    await userEvent.type(within(dialog).getByLabelText('Album'), 'Brat Deluxe')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Save' }))

    await waitFor(() => expect(close).toHaveBeenCalled())
    expect(calls('tags_save')).toEqual([
      {
        request: {
          songs: ['a', 'b'],
          changes: [{ op: 'set', field: 'ALBUM', values: ['Brat Deluxe'], shown: ['Brat'] }],
          allowDownloads: false,
          resolutions: [],
        },
        cover: null,
        continues: false,
      },
    ])
    // The summary, with Undo.
    const toast = (await screen.findByText('2 saved')).closest<HTMLElement>('.pl-toast')!
    await userEvent.click(within(toast).getByRole('button', { name: 'Undo' }))
    await waitFor(() => expect(calls('tags_undo')).toHaveLength(1))
    expect(await screen.findByText('Undone · 2 saved')).toBeInTheDocument()
  })

  it('adds a value to all and removes a value from all where Songs differ', async () => {
    renderEditor()
    const dialog = await screen.findByRole('dialog', { name: 'Edit tags · 2 Songs' })
    await userEvent.click(within(dialog).getByRole('button', { name: 'Remove Billie Eilish from all' }))
    await userEvent.type(within(dialog).getByLabelText("Add a value to every Song's Artist"), 'Lorde{Enter}')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Save' }))

    await waitFor(() => expect(calls('tags_save')).toHaveLength(1))
    expect(calls('tags_save')[0].request.changes).toEqual([
      { op: 'add', field: 'ARTIST', value: 'Lorde' },
      { op: 'remove', field: 'ARTIST', value: 'Billie Eilish' },
    ])
  })

  it("edits one Song's chips as a list and offers its split fixes", async () => {
    view = {
      ...VIEW,
      songs: [song('a')],
      fields: [
        field('ARTIST', {
          multi: true,
          values: ['Tyler', 'The Creator'],
          raw: ['Tyler, The Creator'],
          allValues: ['Tyler', 'The Creator'],
        }),
      ],
      separators: [{ field: 'ARTIST', library: [', ', ' & '], song: null }],
    }
    renderEditor({ songs: ['a'] })
    const dialog = await screen.findByRole('dialog', { name: 'Edit tags' })

    // Never split this value: a Split Exception, then the editor reads the Song again.
    await userEvent.click(within(dialog).getByRole('button', { name: 'Never split…' }))
    expect(within(dialog).getByLabelText('Value of Artist never to split')).toHaveValue('Tyler, The Creator')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Never split' }))
    await waitFor(() => expect(calls('tags_never_split')).toEqual([{ field: 'ARTIST', value: 'Tyler, The Creator' }]))
    await waitFor(() => expect(calls('tags_editor_view')).toHaveLength(2))

    // Separator for this Song…
    await userEvent.click(within(dialog).getByRole('button', { name: 'Separator for this Song…' }))
    const box = within(dialog).getByLabelText('Separators of Artist for this Song, one per line')
    expect(box).toHaveValue(', \n & ')
    fireEvent.change(box, { target: { value: ' + ' } })
    await userEvent.click(within(dialog).getByRole('button', { name: 'Use for this Song' }))
    await waitFor(() =>
      expect(calls('tags_set_song_separators')).toEqual([{ song: 'a', field: 'ARTIST', separators: [' + '] }]),
    )

    await userEvent.click(within(dialog).getByRole('button', { name: 'Remove The Creator' }))
    await userEvent.type(within(dialog).getByLabelText('Add a value to Artist'), 'Kali Uchis{Enter}')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(calls('tags_save')).toHaveLength(1))
    expect(calls('tags_save')[0].request.changes).toEqual([
      { op: 'set', field: 'ARTIST', values: ['Tyler', 'Kali Uchis'], shown: ['Tyler, The Creator'] },
    ])
  })

  it('renames, removes and adds custom fields, and replaces the cover', async () => {
    open.mockResolvedValue('/pictures/front.png')
    renderEditor()
    const dialog = await screen.findByRole('dialog', { name: 'Edit tags · 2 Songs' })
    const extended = within(dialog).getByRole('region', { name: 'Extended fields' })
    await userEvent.click(within(extended).getByRole('button', { name: 'Rename…' }))
    await userEvent.type(within(extended).getByLabelText('New name for CATALOGNUMBER'), '{Backspace>6}')
    await userEvent.click(within(extended).getByRole('button', { name: 'Rename' }))
    await userEvent.type(within(extended).getByLabelText('New field name'), 'mood')
    await userEvent.type(within(extended).getByLabelText('New field value'), 'Dark')
    await userEvent.click(within(extended).getByRole('button', { name: 'Add field' }))
    await userEvent.click(within(dialog).getByRole('button', { name: 'Replace…' }))
    await within(dialog).findByText('New: front.png')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Save' }))

    await waitFor(() => expect(calls('tags_save')).toHaveLength(1))
    const [args] = calls('tags_save')
    expect(args.request.changes).toEqual([
      { op: 'rename', field: 'CATALOGNUMBER', to: 'CATALOG' },
      { op: 'set', field: 'MOOD', values: ['Dark'], shown: null },
    ])
    expect(args.cover).toEqual({ op: 'replace', path: '/pictures/front.png' })
  })

  it('asks before downloading cloud-only files, and can skip them', async () => {
    view = { ...VIEW, cloudOnly: 312, cloudOnlyBytes: 1_900_000_000 }
    renderEditor()
    const dialog = await screen.findByRole('dialog', { name: 'Edit tags · 2 Songs' })
    await userEvent.type(within(dialog).getByLabelText('Album'), '!')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Save' }))

    const ask = await screen.findByRole('dialog', { name: 'Download cloud-only files?' })
    expect(ask).toHaveTextContent('312 files (1.9 GB) will be downloaded and re-uploaded.')
    expect(calls('tags_save')).toHaveLength(0)
    await userEvent.click(within(ask).getByRole('button', { name: 'Download and save' }))
    await waitFor(() => expect(calls('tags_save')).toHaveLength(1))
    expect(calls('tags_save')[0].request.allowDownloads).toBe(true)
  })

  it('asks which value wins where a file changed on disk, then saves those Songs again', async () => {
    saves = [
      {
        saved: 1,
        unchanged: 0,
        skipped: [],
        failed: [],
        conflicts: [
          {
            song: 'b',
            relPath: 'b.mp3',
            title: 'Two',
            result: {
              kind: 'conflict',
              conflicts: [{ field: 'ALBUM', onDisk: ['Brat (Mp3tag)'], shown: ['Brat'], mine: ['New'] }],
            },
          },
        ],
      },
      { saved: 0, unchanged: 1, skipped: [], conflicts: [], failed: [] },
    ]
    const close = renderEditor()
    const dialog = await screen.findByRole('dialog', { name: 'Edit tags · 2 Songs' })
    await userEvent.clear(within(dialog).getByLabelText('Album'))
    await userEvent.type(within(dialog).getByLabelText('Album'), 'New')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Save' }))

    const ask = await screen.findByRole('dialog', { name: 'Changed on disk' })
    expect(ask).toHaveTextContent('Mine: New')
    await userEvent.click(within(ask).getByRole('radio', { name: "The file's: Brat (Mp3tag)" }))
    await userEvent.click(within(ask).getByRole('button', { name: 'Save' }))

    await waitFor(() => expect(close).toHaveBeenCalled())
    const second = calls('tags_save')[1]
    expect(second.request.songs).toEqual(['b'])
    expect(second.request.resolutions).toEqual([{ song: 'b', field: 'ALBUM', keep: 'theirs' }])
    expect(second.continues).toBe(true)
    expect(await screen.findByText('1 saved · 1 already up to date')).toBeInTheDocument()
  })

  it('edits only the fields an Album shares', async () => {
    renderEditor({ album: true })
    const dialog = await screen.findByRole('dialog', { name: 'Edit album' })
    expect(within(dialog).queryByLabelText('Title')).toBeNull()
    expect(within(dialog).getByLabelText('Album')).toBeInTheDocument()
    expect(within(dialog).getByText('Album Artist')).toBeInTheDocument()
    expect(within(dialog).queryByRole('region', { name: 'Extended fields' })).toBeNull()
    expect(within(dialog).getByRole('region', { name: 'Cover art' })).toBeInTheDocument()
  })

  it('shows why a save failed, such as a read-only Library', async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'tags_editor_view') return VIEW
      if (cmd === 'tags_save') throw 'this Library is open read-only'
      return new ArrayBuffer(0)
    })
    const close = renderEditor()
    const dialog = await screen.findByRole('dialog', { name: 'Edit tags · 2 Songs' })
    await userEvent.type(within(dialog).getByLabelText('Album'), '!')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
    expect(await within(dialog).findByRole('alert')).toHaveTextContent('open read-only')
    expect(close).not.toHaveBeenCalled()
  })

  it('opens from a row menu for the selected Songs', async () => {
    render(
      <RouterProvider>
        <SongRowMenu menu={{ songs: ['a', 'b'], at: { x: 0, y: 0 } }} onClose={() => {}} />
        <PlaylistOverlays />
      </RouterProvider>,
    )
    await userEvent.click(screen.getByRole('menuitem', { name: 'Edit tags…' }))
    expect(await screen.findByRole('dialog', { name: 'Edit tags · 2 Songs' })).toBeInTheDocument()
    expect(calls('tags_editor_view')).toEqual([{ songs: ['a', 'b'] }])
  })
})

describe('completions', () => {
  const LIBRARY: Record<string, Completion[]> = {
    ALBUM: [
      { value: 'Discovery', songs: 14 },
      { value: 'Disco Inferno', songs: 3 },
      { value: 'Nu Disco Hits', songs: 2 },
    ],
    ARTIST: [
      { value: 'Daft Punk', songs: 40 },
      { value: 'Charli xcx', songs: 12 },
      { value: 'Dafne', songs: 1 },
    ],
  }

  beforeEach(() => {
    completions = ({ field, typed }) =>
      typed ? (LIBRARY[field] ?? []).filter((c) => c.value.toLowerCase().includes(typed.toLowerCase())) : []
    view = {
      ...VIEW,
      fields: [
        field('TITLE', { values: null, raw: null, allValues: ['One', 'Two'] }),
        field('ARTIST', { multi: true, values: ['Charli xcx'], raw: ['Charli xcx'], allValues: ['Charli xcx'], completes: true }),
        field('ALBUM', { values: ['Brat'], raw: ['Brat'], allValues: ['Brat'], completes: true }),
      ],
    }
  })

  const asked = () => calls('tags_completions').filter((a) => a.typed !== '')

  it('suggests Library values for a single-value field, chosen with the arrows and Enter', async () => {
    renderEditor()
    const dialog = await screen.findByRole('dialog', { name: 'Edit tags · 2 Songs' })
    const album = within(dialog).getByRole('combobox', { name: 'Album' })
    await userEvent.clear(album)
    await userEvent.type(album, 'disc')

    const list = await within(dialog).findByRole('listbox', { name: 'Suggestions' })
    expect(within(list).getAllByRole('option').map((o) => o.firstChild?.textContent)).toEqual([
      'Discovery',
      'Disco Inferno',
      'Nu Disco Hits',
    ])
    // Asked once typing paused, superseding any request still waiting.
    expect(asked().at(-1)).toMatchObject({ field: 'ALBUM', typed: 'disc', latestOnly: true })
    expect(asked().length).toBeLessThan(4)

    await userEvent.keyboard('{ArrowDown}{ArrowDown}')
    expect(album).toHaveAttribute('aria-activedescendant', within(list).getAllByRole('option')[1].id)
    await userEvent.keyboard('{ArrowUp}{Enter}')
    expect(album).toHaveValue('Discovery')
    expect(within(dialog).queryByRole('listbox')).not.toBeInTheDocument()

    await userEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(calls('tags_save')).toHaveLength(1))
    expect(calls('tags_save')[0].request.changes).toEqual([
      { op: 'set', field: 'ALBUM', values: ['Discovery'], shown: ['Brat'] },
    ])
  })

  it('completes each chip, leaving out values already there, and Tab takes the first', async () => {
    renderEditor()
    const dialog = await screen.findByRole('dialog', { name: 'Edit tags · 2 Songs' })
    const input = within(dialog).getByRole('combobox', { name: 'Add a value to Artist' })
    await userEvent.type(input, 'a')
    const list = await within(dialog).findByRole('listbox', { name: 'Suggestions' })
    expect(within(list).getByText('Daft Punk')).toBeInTheDocument()
    expect(within(list).queryByText('Charli xcx')).not.toBeInTheDocument()
    await userEvent.clear(input)
    await userEvent.type(input, 'daf')
    await waitFor(() =>
      expect(within(dialog).getAllByRole('option').map((o) => o.firstChild?.textContent)).toEqual(['Daft Punk', 'Dafne']),
    )
    await userEvent.tab()

    expect(within(dialog).getByText('Daft Punk')).toHaveClass('te-chip')
    expect(input).toHaveValue('')
    expect(input).toHaveFocus()
    await userEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(calls('tags_save')).toHaveLength(1))
    expect(calls('tags_save')[0].request.changes).toEqual([
      { op: 'set', field: 'ARTIST', values: ['Charli xcx', 'Daft Punk'], shown: ['Charli xcx'] },
    ])
  })

  it('closes the list on Escape, leaving the editor and the text as they are', async () => {
    const close = renderEditor()
    const dialog = await screen.findByRole('dialog', { name: 'Edit tags · 2 Songs' })
    const input = within(dialog).getByRole('combobox', { name: 'Add a value to Artist' })
    await userEvent.type(input, 'daf')
    await within(dialog).findByRole('listbox')
    await userEvent.keyboard('{Escape}')

    expect(within(dialog).queryByRole('listbox')).not.toBeInTheDocument()
    expect(close).not.toHaveBeenCalled()
    expect(input).toHaveValue('daf')
    // Enter adds the text as typed.
    await userEvent.keyboard('{Enter}')
    expect(within(dialog).getByText('daf')).toHaveClass('te-chip')
  })

  it('gets the values ready on focus, ignores overtaken answers, and asks nothing for other fields', async () => {
    renderEditor()
    const dialog = await screen.findByRole('dialog', { name: 'Edit tags · 2 Songs' })
    await userEvent.click(within(dialog).getByRole('combobox', { name: 'Album' }))
    await waitFor(() => expect(calls('tags_completions')).toEqual([{ field: 'ALBUM', typed: '', limit: 0, latestOnly: false }]))

    // Overtaken on the Library thread: no list.
    completions = () => null
    await userEvent.type(within(dialog).getByRole('combobox', { name: 'Album' }), 'x')
    await waitFor(() => expect(asked()).toHaveLength(1))
    expect(within(dialog).queryByRole('listbox')).not.toBeInTheDocument()

    await userEvent.type(within(dialog).getByLabelText('Title'), 'Disc')
    await new Promise((r) => setTimeout(r, 150))
    expect(calls('tags_completions').every((a) => a.field === 'ALBUM')).toBe(true)
  })
})

describe('save summaries', () => {
  it('reads as the spec words them', () => {
    const failed = (reason: string) => ({ song: 'x', relPath: 'x', title: null, result: { kind: 'failed' as const, reason } })
    expect(summaryText({ ...SAVED, saved: 498, failed: [failed('rolled back'), failed('rolled back')] })).toBe(
      '498 saved · 2 failed: rolled back',
    )
    expect(summaryText({ ...SAVED, saved: 0 })).toBe('Nothing to save')
    expect(filesAndSize(312, 1_900_000_000)).toBe('312 files (1.9 GB)')
    expect(filesAndSize(1, 512)).toBe('1 file (512 bytes)')
  })
})
