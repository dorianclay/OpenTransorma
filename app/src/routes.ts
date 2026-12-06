// Routes and history for the in-app router (see router.tsx). The app runs in a
// desktop webview with no address bar, so routes are plain values and history
// is a stack we own: back/forward can tell whether there is anywhere to go,
// and tests need no URL setup.
import { createContext, useContext } from 'react'

export type Route =
  | { view: 'home' }
  | { view: 'artists' }
  | { view: 'albums' }
  | { view: 'genres' }
  | { view: 'styles' }
  | { view: 'playlists'; folder?: string }
  /** `folder` or `song`: one to show (expanded to, scrolled into view and highlighted). */
  | { view: 'files'; folder?: string; song?: string }
  | { view: 'crate' }
  | { view: 'artist'; name: string }
  /** `song`: a Song on the Album to highlight and scroll into view. */
  | { view: 'album'; artist: string; title: string; song?: string }
  | { view: 'genre'; name: string }
  | { view: 'style'; name: string }
  | { view: 'song'; id: string }
  | { view: 'playlist'; id: string }
  | { view: 'search'; query: string }
  | { view: 'settings' }

export const HOME: Route = { view: 'home' }

/** A stable string form of a route: used for comparison, React keys and link hrefs. */
export function routePath(route: Route): string {
  const e = encodeURIComponent
  switch (route.view) {
    case 'files':
      return `${route.folder ? `/files/${e(route.folder)}` : '/files'}${route.song ? `?song=${e(route.song)}` : ''}`
    case 'playlists':
      return route.folder ? `/playlists/${e(route.folder)}` : '/playlists'
    case 'artist':
    case 'genre':
    case 'style':
      return `/${route.view}/${e(route.name)}`
    case 'album':
      return `/album/${e(route.artist)}/${e(route.title)}${route.song ? `?song=${e(route.song)}` : ''}`
    case 'song':
    case 'playlist':
      return `/${route.view}/${e(route.id)}`
    case 'search':
      return `/search/${e(route.query)}`
    default:
      return `/${route.view}`
  }
}

/** How many entries back history keeps. */
const MAX_HISTORY = 200

export type History = { entries: Route[]; index: number }
type Action = { type: 'navigate'; route: Route } | { type: 'back' } | { type: 'forward' }

export function reduce(state: History, action: Action): History {
  switch (action.type) {
    case 'navigate': {
      if (routePath(action.route) === routePath(state.entries[state.index])) return state
      const entries = [...state.entries.slice(0, state.index + 1), action.route].slice(-MAX_HISTORY)
      return { entries, index: entries.length - 1 }
    }
    case 'back':
      return state.index > 0 ? { ...state, index: state.index - 1 } : state
    case 'forward':
      return state.index < state.entries.length - 1 ? { ...state, index: state.index + 1 } : state
  }
}

export type Router = {
  route: Route
  navigate: (route: Route) => void
  back: () => void
  forward: () => void
  canGoBack: boolean
  canGoForward: boolean
}

export const RouterContext = createContext<Router | null>(null)

export function useRouter(): Router {
  const router = useContext(RouterContext)
  if (!router) throw new Error('useRouter must be used inside a RouterProvider')
  return router
}
