import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { SongRow } from '../api'
import type { Library } from '../library'
import { PlaylistOverlays } from '../playlists/Overlays'
import { closeDialog } from '../playlists/store'
import { RouterProvider } from '../router'
import { useRouter } from '../routes'
import type { EditorView } from '../tags/api'
import type { ImportReport, ImportView, PatternView, StagedFile } from './api'
import { DropArea } from './ImportControls'
import { ImportPage } from './ImportPage'
import { editStaged } from './open'
import { addedText, captureDrop, stageDrop, useWindowDrop } from './stage'

const { invoke, open } = vi.hoisted(() => ({ invoke: vi.fn(), open: vi.fn() }))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => {} }))
vi.mock('@tauri-apps/plugin-dialog', () => ({ open }))

const OLD: SongRow = {
  id: 'old',
  relPath: 'Album/01 Song.mp3',
  title: 'Song',
  artist: 'Band',
  album: 'Album',
  durationMs: 200_000,
  status: 'present',
  cloudOnly: false,
  tagsState: 'read',
}

function staged(id: string, over: Partial<StagedFile> = {}): StagedFile {
  return {
    id,
    name: `${id}.mp3`,
    original: `/Downloads/${id}.mp3`,
    originalGone: false,
    edited: false,
    title: `Title ${id}`,
    artist: 'Band',
    album: 'Record',
    durationMs: 185_000,
    format: 'MP3',
    gaps: [],
    loose: false,
    problem: null,
    readOnlyTags: false,
    duplicates: [],
    duplicate: 'skip',
    destination: null,
    planned: `Band/Record/${id}.mp3`,
    renamed: false,
    convertTo: null,
    suggestions: [],
    ...over,
  }
}

const PATTERN: PatternView = {
  template: '{album artist}/{album}/[{track:2} ]{title}',
  compilations: 'Compilations',
  words: 'Folders: album artist › album. File names: track number and title.',
  source: 'learned',
  checked: 200,
  explained: 190,
  confidence: 0.95,
  learnedTemplate: '{album artist}/{album}/[{track:2} ]{title}',
}

const REPORT: ImportReport = {
  imported: [
    { file: 'a', name: 'a.mp3', relPath: 'a.mp3', song: 's1', replaced: false, note: null, original: '/Downloads/a.mp3' },
  ],
  skipped: [{ file: 'b', name: 'b.mp3', reason: 'Already in your library.' }],
  failed: [],
}

const EDITOR: EditorView = {
  songs: [{ id: 'a', relPath: 'a.mp3', title: 'Title a', cloudOnly: false, blocked: null }],
  fields: [{ field: 'TITLE', common: true, multi: false, values: ['Title a'], raw: ['Title a'], allValues: [], completes: false }],
  cloudOnly: 0,
  cloudOnlyBytes: 0,
  separators: [],
}

let view: ImportView
const calls = (cmd: string) => invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args)

beforeEach(() => {
  invoke.mockReset()
  open.mockReset()
  closeDialog()
  view = {
    files: [
      staged('a', { gaps: ['ARTIST', 'YEAR'], loose: true, album: null, artist: null }),
      staged('b', { duplicates: [OLD] }),
      staged('c', { problem: { cause: 'damaged', detail: 'bad frame' } }),
    ],
    readOnly: false,
    rootFolder: '/Music',
    pattern: PATTERN,
  }
  invoke.mockImplementation(async (cmd: string) => {
    switch (cmd) {
      case 'import_view':
        return view
      case 'import_count':
        return view.files.length
      case 'import_run':
        return REPORT
      case 'import_trash_originals':
        return { moved: 1, failed: [] }
      case 'import_editor_view':
        return EDITOR
      case 'import_save':
        return { saved: 1, unchanged: 0, skipped: [], conflicts: [], failed: [] }
      case 'import_add':
        return { added: ['x'], already: 0, inRootFolder: 0, notAudio: 0, failed: [] }
      case 'import_add_contents':
        return { added: ['y'], already: 0, inRootFolder: 0, notAudio: 0, failed: [] }
      case 'import_dropped_paths':
        return null
      default:
        return null
    }
  })
})

const openLibrary = (): Library => ({
  status: {
    state: 'open',
    libraryId: 'L',
    rootFolder: '/Music',
    readOnly: null,
    divergence: null,
    activity: { kind: 'idle' },
  },
  progress: null,
  error: null,
  chooseRootFolder: vi.fn(async () => true),
  answerLease: vi.fn(async () => {}),
  answerDivergence: vi.fn(async () => {}),
  rescan: vi.fn(async () => {}),
})

function renderPage() {
  return render(
    <RouterProvider initial={{ view: 'import' }}>
      <ImportPage library={openLibrary()} />
      <PlaylistOverlays />
    </RouterProvider>,
  )
}

describe('the Import page', () => {
  it('lists staged files with their tags, length, format, gaps and problems', async () => {
    renderPage()
    const a = await screen.findByRole('listitem', { name: 'Title a' })
    expect(within(a).getByText('No artist')).toBeInTheDocument()
    expect(within(a).getByText(/3:05 · MP3/)).toBeInTheDocument()
    expect(within(a).getByText(/Missing: artist, year/)).toBeInTheDocument()
    expect(within(a).getByText(/No album \(a loose track\)/)).toBeInTheDocument()
    const c = screen.getByRole('listitem', { name: 'Title c' })
    expect(within(c).getByText(/Can't be played: The file is damaged\./)).toBeInTheDocument()
    // a will be imported; b is a duplicate skipped by default; c can't be played.
    expect(screen.getByRole('button', { name: 'Import 1 file' })).toBeEnabled()
  })

  it('flags files already in the library, skipped unless the user chooses', async () => {
    renderPage()
    const b = await screen.findByRole('listitem', { name: 'Title b' })
    expect(within(b).getByText(/Already in your library: Song/)).toBeInTheDocument()
    const choice = within(b).getByRole('combobox')
    expect(choice).toHaveValue('skip')
    expect(within(choice).getAllByRole('option').map((o) => o.textContent)).toEqual(['Skip', 'Replace', 'Keep both'])
    await userEvent.selectOptions(choice, 'replace')
    expect(calls('import_set_duplicate')).toEqual([{ files: ['b'], duplicate: 'replace' }])
  })

  it('imports, reports, and offers to move the originals to the Trash', async () => {
    renderPage()
    await userEvent.click(await screen.findByRole('button', { name: 'Import 1 file' }))
    expect(calls('import_run')).toEqual([{ folder: null, organize: true }])
    const done = await screen.findByRole('region', { name: 'Import finished' })
    expect(within(done).getByText('1 imported · 1 skipped')).toBeInTheDocument()
    await userEvent.click(within(done).getByRole('button', { name: 'Move the originals to the Trash' }))
    expect(calls('import_trash_originals')).toHaveLength(1)
    expect(await within(done).findByText('1 original moved to the Trash')).toBeInTheDocument()
  })

  it('shows where each file goes, and the pattern learned from the library in words', async () => {
    view = {
      ...view,
      files: [staged('a'), staged('b', { planned: 'Band/Record/b (2).mp3', renamed: true })],
    }
    renderPage()
    const where = await screen.findByRole('region', { name: 'Where files go' })
    expect(within(where).getByText(/Folders: album artist › album\. File names: track number and title\./)).toBeInTheDocument()
    expect(within(where).getByText(/fits 190 of the 200 songs checked \(95%\)/)).toBeInTheDocument()
    expect(within(where).getByRole('radio', { name: 'Into folders, the way your library is organized' })).toBeChecked()
    const a = screen.getByRole('listitem', { name: 'Title a' })
    expect(within(a).getByText('Band/Record/a.mp3')).toBeInTheDocument()
    const b = screen.getByRole('listitem', { name: 'Title b' })
    expect(within(b).getByText('Band/Record/b (2).mp3')).toBeInTheDocument()
    expect(within(b).getByText(/a number was added: that name is taken/)).toBeInTheDocument()
  })

  it('says when the library has no clear pattern', async () => {
    view = { ...view, pattern: { ...PATTERN, source: 'fallback', confidence: 0.3 } }
    renderPage()
    expect(await screen.findByText(/no clear pattern \(the closest fits 30%/)).toBeInTheDocument()
  })

  it('edits the pattern, and goes back to the learned one', async () => {
    renderPage()
    await userEvent.click(await screen.findByRole('button', { name: 'Edit pattern…' }))
    fireEvent.change(screen.getByLabelText('Pattern'), { target: { value: '{artist}/{title}' } })
    fireEvent.change(screen.getByLabelText('Compilations folder'), { target: { value: 'Mixes' } })
    await userEvent.click(screen.getByRole('button', { name: 'Save pattern' }))
    expect(calls('import_set_pattern')).toEqual([{ template: '{artist}/{title}', compilations: 'Mixes' }])
    await waitFor(() => expect(screen.queryByLabelText('Pattern')).not.toBeInTheDocument())
  })

  it('shows why a pattern is refused', async () => {
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'import_set_pattern') throw 'There is no {name} field: use album artist, artist, album, title, year, track, disc or genre.'
      return cmd === 'import_view' ? view : null
    })
    renderPage()
    await userEvent.click(await screen.findByRole('button', { name: 'Edit pattern…' }))
    fireEvent.change(screen.getByLabelText('Pattern'), { target: { value: '{name}' } })
    await userEvent.click(screen.getByRole('button', { name: 'Save pattern' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('There is no {name} field')
    expect(screen.getByLabelText('Pattern')).toBeInTheDocument()
  })

  it('goes back to the learned pattern from the user\'s own', async () => {
    view = { ...view, pattern: { ...PATTERN, source: 'custom' } }
    renderPage()
    expect(await screen.findByText(/Your own pattern\./)).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Use the learned pattern' }))
    expect(calls('import_set_pattern')).toEqual([{ template: null, compilations: null }])
  })

  it('changes where one file goes, and puts it back where the pattern says', async () => {
    view = { ...view, files: [staged('a'), staged('b', { destination: 'Mine/b.mp3', planned: 'Mine/b.mp3' })] }
    renderPage()
    const a = await screen.findByRole('listitem', { name: 'Title a' })
    await userEvent.click(within(a).getByRole('button', { name: 'Change…' }))
    const input = within(a).getByLabelText('Destination of Title a')
    expect(input).toHaveValue('Band/Record/a.mp3')
    fireEvent.change(input, { target: { value: 'Elsewhere/My a' } })
    await userEvent.click(within(a).getByRole('button', { name: 'Save' }))
    expect(calls('import_set_destination')).toEqual([{ file: 'a', destination: 'Elsewhere/My a' }])
    const b = screen.getByRole('listitem', { name: 'Title b' })
    expect(within(b).getByText('Mine/b.mp3')).toBeInTheDocument()
    await userEvent.click(within(b).getByRole('button', { name: 'Use the pattern' }))
    expect(calls('import_set_destination')[1]).toEqual({ file: 'b', destination: null })
  })

  it('imports into a folder chosen inside the root folder, and refuses one outside it', async () => {
    renderPage()
    await userEvent.click(await screen.findByRole('radio', { name: /All into one folder/ }))
    expect(within(screen.getByRole('listitem', { name: 'Title a' })).getByText('a.mp3', { selector: '.import-path' })).toBeInTheDocument()
    open.mockResolvedValueOnce('/Elsewhere')
    await userEvent.click(await screen.findByRole('button', { name: 'Choose folder…' }))
    expect(await screen.findByRole('alert')).toHaveTextContent("Choose a folder inside your library's folder.")
    open.mockResolvedValueOnce('/Music/Imports')
    await userEvent.click(screen.getByRole('button', { name: 'Choose folder…' }))
    expect(await screen.findByText('Music/Imports')).toBeInTheDocument()
    expect(within(screen.getByRole('listitem', { name: 'Title a' })).getByText('Imports/a.mp3')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Import 1 file' }))
    expect(calls('import_run')).toEqual([{ folder: '/Music/Imports', organize: false }])
  })

  it('refuses to import into a read-only library, saying why', async () => {
    view = { ...view, readOnly: true }
    renderPage()
    expect(await screen.findByRole('note')).toHaveTextContent('open read-only, so nothing can be imported')
    expect(screen.getByRole('button', { name: 'Import 1 file' })).toBeDisabled()
  })

  it('removes the selected files from the import', async () => {
    renderPage()
    await userEvent.click(await screen.findByRole('checkbox', { name: 'Select Title a' }))
    await userEvent.click(screen.getByRole('button', { name: 'Remove from import' }))
    expect(calls('import_remove')).toEqual([{ files: ['a'] }])
  })

  it('looks staged files up online and accepts a suggestion', async () => {
    view = {
      ...view,
      files: [
        staged('a', {
          suggestions: [
            {
              field: 'ARTIST',
              current: [],
              suggested: ['Found Band'],
              source: 'musicBrainz',
              releaseTitle: 'Record',
              confidence: 0.9,
              mediaType: null,
            },
          ],
        }),
      ],
    }
    invoke.mockImplementation(async (cmd: string) =>
      cmd === 'import_view'
        ? view
        : cmd === 'import_look_up'
          ? { suggestions: 1, tooLittle: 0 }
          : cmd === 'import_accept'
            ? { saved: 1, unchanged: 0, skipped: [], conflicts: [], failed: [] }
            : null,
    )
    renderPage()
    await userEvent.click(await screen.findByRole('button', { name: 'Look up online…' }))
    expect(calls('import_look_up')).toEqual([{ files: ['a'] }])
    await userEvent.click(screen.getByRole('button', { name: '1 suggestion from online lookup' }))
    expect(screen.getByText('Found Band')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Accept' }))
    expect(calls('import_accept')).toEqual([{ file: 'a', fields: ['ARTIST'] }])
  })

  it('opens the tag editor on staged files, saving to their copies', async () => {
    render(<PlaylistOverlays />)
    act(() => editStaged(['a']))
    const dialog = await screen.findByRole('dialog', { name: 'Edit tags' })
    expect(calls('import_editor_view')).toEqual([{ files: ['a'] }])
    expect(within(dialog).queryByText('Separator for this Song…')).not.toBeInTheDocument()
    const title = within(dialog).getByLabelText('Title')
    await userEvent.clear(title)
    await userEvent.type(title, 'New')
    await userEvent.click(within(dialog).getByRole('button', { name: 'Save' }))
    await waitFor(() => expect(calls('import_save')).toHaveLength(1))
    expect(calls('import_save')[0]).toMatchObject({
      request: { songs: ['a'], changes: [{ op: 'set', field: 'TITLE', values: ['New'] }] },
    })
    expect(calls('tags_save')).toHaveLength(0)
  })
})

describe('getting files in', () => {
  it('stages dropped files by path where the system gives them', async () => {
    invoke.mockImplementation(async (cmd: string) =>
      cmd === 'import_dropped_paths'
        ? ['/Downloads/a.mp3']
        : { added: ['x'], already: 0, inRootFolder: 0, notAudio: 0, failed: [] },
    )
    const file = new File(['x'], 'a.mp3')
    await stageDrop({ names: ['a.mp3'], files: [file], entries: [null] })
    expect(calls('import_dropped_paths')).toEqual([{ names: ['a.mp3'] }])
    expect(calls('import_add')).toEqual([{ paths: ['/Downloads/a.mp3'] }])
    expect(calls('import_add_contents')).toHaveLength(0)
  })

  it('sends the contents of dropped audio files when there are no paths', async () => {
    const song = new File(['bytes'], 'Café #1.mp3')
    const notes = new File(['hi'], 'notes.txt')
    await stageDrop({ names: [song.name, notes.name], files: [song, notes], entries: [] })
    const sent = invoke.mock.calls.filter(([c]) => c === 'import_add_contents')
    expect(sent).toHaveLength(1)
    expect(sent[0][2]).toEqual({ headers: { 'x-file-name': encodeURIComponent('Café #1.mp3') } })
  })

  it('opens the Import page when files are dropped anywhere on the window', async () => {
    function Probe() {
      const over = useWindowDrop()
      const { route } = useRouter()
      return (
        <p>
          {route.view} {over ? 'over' : 'out'}
        </p>
      )
    }
    render(
      <RouterProvider initial={{ view: 'home' }}>
        <Probe />
      </RouterProvider>,
    )
    const data = {
      types: ['Files'],
      files: [new File(['x'], 'a.mp3')],
      items: [],
      dropEffect: 'none',
    } as unknown as DataTransfer
    act(() => {
      fireEvent(window, Object.assign(new Event('dragenter'), { dataTransfer: data }))
    })
    expect(screen.getByText('home over')).toBeInTheDocument()
    act(() => {
      fireEvent(window, Object.assign(new Event('drop', { cancelable: true }), { dataTransfer: data }))
    })
    expect(screen.getByText('import out')).toBeInTheDocument()
    await waitFor(() => expect(calls('import_add_contents')).toHaveLength(1))
  })

  it('leaves drags of songs inside the app alone', () => {
    function Probe() {
      const over = useWindowDrop()
      return <p>{over ? 'over' : 'out'}</p>
    }
    render(
      <RouterProvider>
        <Probe />
      </RouterProvider>,
    )
    const data = { types: ['application/x-opentransorma-songs'], files: [], items: [] } as unknown as DataTransfer
    act(() => {
      fireEvent(window, Object.assign(new Event('dragenter'), { dataTransfer: data }))
    })
    expect(screen.getByText('out')).toBeInTheDocument()
    expect(captureDrop(data).names).toEqual([])
  })

  it('offers a drop area and Import… buttons on the Files tab', async () => {
    open.mockResolvedValueOnce(['/Downloads/a.mp3', '/Downloads/b.flac'])
    render(
      <RouterProvider initial={{ view: 'files' }}>
        <DropArea />
      </RouterProvider>,
    )
    expect(screen.getByText(/Drop audio files or folders here/)).toBeInTheDocument()
    expect(await screen.findByRole('link', { name: '3 files waiting to be imported' })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Import…' }))
    expect(calls('import_add')).toEqual([{ paths: ['/Downloads/a.mp3', '/Downloads/b.flac'] }])
    expect(screen.getByRole('button', { name: 'Import a folder…' })).toBeInTheDocument()
  })

  it('says what staging did in plain words', () => {
    expect(addedText({ added: ['a', 'b'], already: 1, inRootFolder: 0, notAudio: 1, failed: [] })).toBe(
      "2 files ready to import · 1 already waiting · 1 file isn't audio",
    )
    expect(
      addedText({ added: [], already: 0, inRootFolder: 2, notAudio: 0, failed: [{ path: 'x', reason: 'gone' }] }),
    ).toBe("No new files to import · 2 already in your library's folder · 1 couldn't be read: gone")
  })
})
