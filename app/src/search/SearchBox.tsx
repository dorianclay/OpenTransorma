// The search box in the top bar. As the user types, a drop-down lists the best
// Artists, Albums and Songs; choosing one opens it (a Song opens its Album with it
// highlighted, or its Song page). A Song plays from its Play button or Shift+Enter.
// Enter (with nothing picked) opens the full results page. When nothing matches, it offers "Did you mean …?". `/` (or Cmd/Ctrl+F)
// focuses it from anywhere.
//
// It is a searchbox with a listbox of options (aria-activedescendant): focus
// stays in the box while Up/Down move through the options.
import { useEffect, useId, useRef, useState } from 'react'
import type { FormEvent, KeyboardEvent, ReactNode } from 'react'
import type { SongRow } from '../api'
import { isEditable } from '../keys'
import { openItemMenu } from '../menus/items'
import type { At, Item } from '../menus/items'
import { isMenuKey, menuPointOf } from '../menus/webviewMenu'
import { songName } from '../player'
import { useRouter } from '../routes'
import { useOpenSong } from '../browse/openSong'
import { Icon } from '../shell/Icon'
import type { AlbumMatch, ArtistMatch, Limits, SearchView } from './api'
import { playSearch } from './api'
import { useSearch } from './useSearch'
import './search.css'

/** How many of each kind the drop-down shows. */
const DROPDOWN_LIMITS: Limits = { songs: 6, artists: 4, albums: 4 }

type Option =
  | { kind: 'artist'; artist: ArtistMatch }
  | { kind: 'album'; album: AlbumMatch }
  | { kind: 'song'; index: number; song: SongRow }
  | { kind: 'all' }
  | { kind: 'suggestion'; text: string }

function optionsOf(view: SearchView): Option[] {
  const options: Option[] = [
    ...view.artists.items.map((artist): Option => ({ kind: 'artist', artist })),
    ...view.albums.items.map((album): Option => ({ kind: 'album', album })),
    ...view.songs.map((song, index): Option => ({ kind: 'song', index, song })),
  ]
  if (options.length > 0) options.push({ kind: 'all' })
  else if (view.suggestion) options.push({ kind: 'suggestion', text: view.suggestion })
  return options
}

/** What a result's menu is for; "Show all results" and "Did you mean" have none. */
function itemOfOption(option: Option): Item | null {
  switch (option.kind) {
    case 'artist':
      return { kind: 'artist', name: option.artist.name }
    case 'album':
      return { kind: 'album', artist: option.album.albumArtist, title: option.album.title }
    case 'song':
      return { kind: 'song', id: option.song.id, row: option.song }
    default:
      return null
  }
}

export function SearchBox() {
  const { navigate } = useRouter()
  const openSong = useOpenSong()
  const [query, setQuery] = useState('')
  const [focused, setFocused] = useState(false)
  // Closed with Escape or by choosing something, until the query changes.
  const [dismissed, setDismissed] = useState(false)
  const [active, setActive] = useState(-1)
  const [error, setError] = useState<string | null>(null)
  const input = useRef<HTMLInputElement>(null)
  const id = useId()
  const listId = `${id}-results`
  const optionId = (i: number) => `${id}-option-${i}`

  const found = useSearch(query, DROPDOWN_LIMITS, { latestOnly: true })
  const options = found.view ? optionsOf(found.view) : []
  const open = focused && !dismissed && query.trim() !== '' && (found.view !== null || found.error !== null)
  const current = active < options.length ? active : -1

  // "/" (or Cmd/Ctrl+F) jumps to search from anywhere.
  useEffect(() => {
    function onKey(e: globalThis.KeyboardEvent) {
      const find = (e.metaKey || e.ctrlKey) && !e.altKey && e.key.toLowerCase() === 'f'
      const slash = e.key === '/' && !e.metaKey && !e.ctrlKey && !e.altKey && !isEditable(e.target)
      if (find || slash) {
        e.preventDefault()
        input.current?.focus()
        input.current?.select()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  function changeQuery(text: string) {
    setQuery(text)
    setDismissed(false)
    setActive(-1)
    setError(null)
  }

  function showAll() {
    const q = query.trim()
    if (!q) return
    setDismissed(true)
    navigate({ view: 'search', query: q })
  }

  async function choose(option: Option) {
    switch (option.kind) {
      case 'artist':
        setDismissed(true)
        navigate({ view: 'artist', name: option.artist.name })
        return
      case 'album':
        setDismissed(true)
        navigate({ view: 'album', artist: option.album.albumArtist, title: option.album.title })
        return
      case 'all':
        showAll()
        return
      case 'suggestion':
        changeQuery(option.text)
        return
      case 'song':
        setDismissed(true)
        await openSong(option.song.id)
    }
  }

  /** Plays the drop-down's Songs from this one, as a Queue started from the search. */
  async function play(option: Extract<Option, { kind: 'song' }>) {
    const songs = found.view?.songs.map((s) => s.id) ?? []
    try {
      await playSearch(songs, option.index, found.query)
      setDismissed(true)
    } catch (e) {
      setError(`Couldn't play ${songName(option.song)}: ${e}`)
    }
  }

  /** Opens a result's menu in place of the drop-down. */
  function openMenu(option: Option, at: At) {
    const item = itemOfOption(option)
    if (!item) return
    setDismissed(true)
    openItemMenu(item, at)
  }

  function submit(e: FormEvent) {
    e.preventDefault()
    if (open && current >= 0) void choose(options[current])
    else showAll()
  }

  function onKeyDown(e: KeyboardEvent<HTMLInputElement>) {
    // The menu key on a picked result opens its menu; otherwise it is the text box's.
    if (isMenuKey(e) && open && current >= 0) {
      e.preventDefault()
      const option = document.getElementById(optionId(current))
      if (option) openMenu(options[current], menuPointOf(option))
      return
    }
    // Shift+Enter on a Song plays it instead of opening it.
    if (e.key === 'Enter' && e.shiftKey && open && current >= 0) {
      const option = options[current]
      if (option.kind === 'song') {
        e.preventDefault()
        void play(option)
        return
      }
    }
    if (e.key === 'Escape') {
      if (open) {
        e.preventDefault()
        setDismissed(true)
      } else {
        e.currentTarget.blur()
      }
      return
    }
    const step = e.key === 'ArrowDown' ? 1 : e.key === 'ArrowUp' ? -1 : 0
    if (step === 0 || options.length === 0) return
    e.preventDefault()
    if (!open) {
      setDismissed(false)
      setActive(step > 0 ? 0 : options.length - 1)
      return
    }
    // From the box, Down goes to the first option and Up to the last; past either end, back to the box.
    const next = current + step
    setActive(next < -1 ? options.length - 1 : next >= options.length ? -1 : next)
  }

  return (
    <form
      role="search"
      className="search"
      onSubmit={submit}
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget)) setFocused(false)
      }}
    >
      <Icon name="search" size={16} />
      <input
        ref={input}
        type="search"
        aria-label="Search"
        placeholder="Search songs, artists, albums, styles…  /"
        value={query}
        onChange={(e) => changeQuery(e.target.value)}
        onFocus={() => setFocused(true)}
        onKeyDown={onKeyDown}
        aria-autocomplete="list"
        aria-controls={open ? listId : undefined}
        aria-activedescendant={open && current >= 0 ? optionId(current) : undefined}
        autoComplete="off"
        spellCheck={false}
      />
      {open && (
        <div
          id={listId}
          role="listbox"
          aria-label="Search results"
          className="search-dropdown"
          // Keep focus in the box, so choosing with the mouse doesn't close the list first.
          onMouseDown={(e) => e.preventDefault()}
        >
          {error && (
            <p role="alert" className="search-note error-text">
              {error}
            </p>
          )}
          {found.error ? (
            <p className="search-note muted">{found.error}</p>
          ) : (
            <Dropdown
              query={found.query}
              options={options}
              active={current}
              optionId={optionId}
              onChoose={(i) => void choose(options[i])}
              onPlay={(i) => {
                const option = options[i]
                if (option.kind === 'song') void play(option)
              }}
              onHover={setActive}
              onMenu={(i, at) => openMenu(options[i], at)}
            />
          )}
        </div>
      )}
    </form>
  )
}

const GROUPS: [Option['kind'], string][] = [
  ['artist', 'Artists'],
  ['album', 'Albums'],
  ['song', 'Songs'],
]

function Dropdown({
  query,
  options,
  active,
  optionId,
  onChoose,
  onPlay,
  onHover,
  onMenu,
}: {
  query: string
  options: Option[]
  active: number
  optionId: (i: number) => string
  onChoose: (i: number) => void
  onPlay: (i: number) => void
  onHover: (i: number) => void
  onMenu: (i: number, at: At) => void
}) {
  const item = (i: number, children: ReactNode, extra?: { status?: string }) => (
    <div
      key={i}
      id={optionId(i)}
      role="option"
      aria-selected={i === active}
      data-status={extra?.status}
      className="search-option"
      onClick={() => onChoose(i)}
      onContextMenu={(e) => {
        e.preventDefault()
        onMenu(i, { x: e.clientX, y: e.clientY })
      }}
      onMouseMove={() => {
        if (i !== active) onHover(i)
      }}
    >
      {children}
    </div>
  )
  const indexed = options.map((option, i) => ({ option, i }))
  const suggestion = indexed.find(({ option }) => option.kind === 'suggestion')
  const all = indexed.find(({ option }) => option.kind === 'all')

  return (
    <>
      {GROUPS.map(([kind, label]) => {
        const group = indexed.filter(({ option }) => option.kind === kind)
        if (group.length === 0) return null
        const headingId = `${optionId(group[0].i)}-group`
        return (
          <div key={kind} role="group" aria-labelledby={headingId} className="search-group">
            <div id={headingId} className="search-group-label" role="presentation">
              {label}
            </div>
            {group.map(({ option, i }) => optionContent(option, i, item, onPlay))}
          </div>
        )
      })}
      {suggestion?.option.kind === 'suggestion' && (
        <>
          <p className="search-note muted">Nothing matches “{query}”.</p>
          {item(
            suggestion.i,
            <span>
              Did you mean <strong>{suggestion.option.text}</strong>?
            </span>,
          )}
        </>
      )}
      {!suggestion && !all && <p className="search-note muted">Nothing matches “{query}”.</p>}
      {all && item(all.i, <span className="search-all">Show all results for “{query}”</span>)}
    </>
  )
}

function optionContent(
  option: Option,
  i: number,
  item: (i: number, children: ReactNode, extra?: { status?: string }) => ReactNode,
  onPlay: (i: number) => void,
): ReactNode {
  switch (option.kind) {
    case 'artist':
      return item(i, <span className="ell">{option.artist.name}</span>)
    case 'album':
      return item(
        i,
        <>
          <span className="ell">{option.album.title}</span>
          <span className="ell muted small">{option.album.albumArtist}</span>
        </>,
      )
    case 'song': {
      const { song } = option
      // Marked as the Files view marks them: (missing), (unimportable)…
      const status = song.status === 'present' ? '' : song.status
      return item(
        i,
        <>
          <span className="ell">
            {songName(song)}
            {song.cloudOnly && <span className="muted"> (cloud-only)</span>}
            {status && <span className="muted"> ({status})</span>}
          </span>
          {song.artist && <span className="ell muted small">{song.artist}</span>}
          {/* Not a tab stop: focus stays in the box, where Shift+Enter plays. */}
          <button
            type="button"
            tabIndex={-1}
            className="search-play"
            aria-label={`Play ${songName(song)}`}
            title="Play (Shift+Enter)"
            onClick={(e) => {
              e.stopPropagation()
              onPlay(i)
            }}
          >
            <Icon name="play" size={12} />
          </button>
        </>,
        { status: song.status },
      )
    }
    default:
      return null
  }
}
