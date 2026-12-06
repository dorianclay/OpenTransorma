import { act, fireEvent, render, screen } from '@testing-library/react'
import { useEffect, useRef } from 'react'
import { describe, expect, it, onTestFinished, vi } from 'vitest'
import type { SongRow } from './api'
import { RouterProvider } from './router'
import type { Route, Router } from './routes'
import { routePath, useRouter } from './routes'
import { useScrollRestore } from './scroll'
import { ScrollPage } from './ScrollPage'
import { SongTable } from './views/SongTable'

const A: Route = { view: 'artist', name: 'A' }
const B: Route = { view: 'artist', name: 'B' }

let router: Router

/** A page that scrolls as a whole, with a shelf that scrolls sideways. */
function Page({ name, ready }: { name: string; ready: boolean }) {
  useScrollRestore('page', ready)
  const shelf = useRef<HTMLUListElement>(null)
  useScrollRestore('shelf', ready, { element: shelf })
  return (
    <section>
      <h1>{name}</h1>
      <ul ref={shelf} aria-label="Shelf" />
    </section>
  )
}

const songs = Array.from({ length: 1000 }, (_, i): SongRow => ({
  id: `s${i}`,
  relPath: `f/${i}.flac`,
  title: `Song ${i}`,
  artist: null,
  album: null,
  durationMs: 1000,
  status: 'present',
  cloudOnly: false,
  tagsState: 'read',
}))

/** A page with a virtualized Song list whose rows arrive later. */
function ListPage({ ready }: { ready: boolean }) {
  return (
    <SongTable
      count={ready ? songs.length : 0}
      rowAt={(i) => songs[i]}
      label="Songs"
      currentId={null}
      onPlay={vi.fn()}
    />
  )
}

function Shell({ ready, list }: Props) {
  const current = useRouter()
  useEffect(() => {
    router = current
  })
  const { route } = current
  const name = route.view === 'artist' ? route.name : route.view
  return (
    <ScrollPage className="page scroll" key={routePath(route)}>
      {list && name === 'A' ? <ListPage ready={ready} /> : <Page name={name} ready={ready} />}
    </ScrollPage>
  )
}

type Props = { ready: boolean; list?: boolean }

/** The app: a router and its page; `rerender` changes whether the page's data is there. */
function app(props: Props = { ready: true }) {
  const tree = (p: Props) => (
    <RouterProvider initial={A}>
      <Shell {...p} />
    </RouterProvider>
  )
  const view = render(tree(props))
  return { rerender: (p: Props) => view.rerender(tree(p)) }
}

const page = () => screen.getByRole('heading').closest('.page') as HTMLElement
const shelf = () => screen.getByRole('list', { name: 'Shelf' })

function scroll(el: HTMLElement, to: { top?: number; left?: number }) {
  if (to.top !== undefined) el.scrollTop = to.top
  if (to.left !== undefined) el.scrollLeft = to.left
  fireEvent.scroll(el)
}

describe('Back and Forward restore the scroll position', () => {
  it('puts a page and its shelf back where they were on Back and Forward', () => {
    app()
    scroll(page(), { top: 500 })
    scroll(shelf(), { left: 320 })

    act(() => router.navigate(B))
    expect(screen.getByRole('heading')).toHaveTextContent('B')
    scroll(page(), { top: 90 })

    act(() => router.back())
    expect(screen.getByRole('heading')).toHaveTextContent('A')
    expect(page().scrollTop).toBe(500)
    expect(shelf().scrollLeft).toBe(320)

    act(() => router.forward())
    expect(screen.getByRole('heading')).toHaveTextContent('B')
    expect(page().scrollTop).toBe(90)
  })

  it('starts a new navigation at the top, even to a page seen before', () => {
    app()
    scroll(page(), { top: 500 })
    act(() => router.navigate(B))
    expect(page().scrollTop).toBe(0)
    // A again, as a new entry: the old entry's position is not used.
    act(() => router.navigate(A))
    expect(screen.getByRole('heading')).toHaveTextContent('A')
    expect(page().scrollTop).toBe(0)
    expect(shelf().scrollLeft).toBe(0)
  })

  it('waits for the page’s data before restoring', () => {
    const { rerender } = app({ ready: true })
    scroll(page(), { top: 500 })
    act(() => router.navigate(B))
    rerender({ ready: false })
    act(() => router.back())
    expect(page().scrollTop).toBe(0)
    // Scrolling while it loads (e.g. the browser clamping) doesn't overwrite what was kept.
    fireEvent.scroll(page())

    rerender({ ready: true })
    expect(page().scrollTop).toBe(500)
  })

  it('brings a virtualized list back to the same rows once its rows are counted', () => {
    // jsdom does no layout: give the list the height of its rows, so it can scroll that far.
    const height = vi.spyOn(Element.prototype, 'scrollHeight', 'get').mockReturnValue(songs.length * 40)
    onTestFinished(() => height.mockRestore())
    const { rerender } = app({ ready: true, list: true })
    const body = () => screen.getAllByRole('rowgroup')[1]
    scroll(body(), { top: 100 * 40 + 10 })
    expect(screen.getByRole('cell', { name: 'Song 100' })).toBeInTheDocument()

    act(() => router.navigate(B))
    rerender({ ready: false, list: true })
    act(() => router.back())
    expect(body().scrollTop).toBe(0)

    rerender({ ready: true, list: true })
    expect(body().scrollTop).toBe(4010)
    // A browser tells the list it scrolled; jsdom doesn't.
    fireEvent.scroll(body())
    expect(screen.getByRole('cell', { name: 'Song 100' })).toBeInTheDocument()
    expect(screen.queryByRole('cell', { name: 'Song 0' })).not.toBeInTheDocument()
  })
})
