// The items a right-click menu can be for (docs/spec/browse.md, "Right-click menus"),
// and the one menu open for an item that isn't a row of a list. Anything showing an
// item calls `openItemMenu`; <ItemMenus> draws the menu. No components here, so links
// (router.tsx) can use it.
import { useSyncExternalStore } from 'react'
import type { MouseEvent } from 'react'
import type { SongRow } from '../api'
import type { Route } from '../routes'

export type At = { x: number; y: number }

/** An Album, Artist, Genre or Style, as links name it; the core finds its key. */
export type Entity =
  | { kind: 'album'; artist: string; title: string }
  | { kind: 'artist' | 'genre' | 'style'; name: string }

/** `playing`: the Song shown as playing now, which needs no Play or Play next. */
export type SongItem = { kind: 'song'; id: string; row?: SongRow; playing?: boolean }

export type Item = Entity | SongItem

/** The item a link leads to, or null when it leads to something without a menu here. */
export function itemOf(route: Route): Item | null {
  switch (route.view) {
    case 'album':
      return { kind: 'album', artist: route.artist, title: route.title }
    case 'artist':
    case 'genre':
    case 'style':
      return { kind: route.view, name: route.name }
    case 'song':
      return { kind: 'song', id: route.id }
    default:
      return null
  }
}

type Open = { id: number; item: Item; at: At }

let open: Open | null = null
let nextId = 1
const subscribers = new Set<() => void>()

function set(value: Open | null) {
  open = value
  subscribers.forEach((notify) => notify())
}

function subscribe(notify: () => void) {
  subscribers.add(notify)
  return () => subscribers.delete(notify)
}

export function useOpenItemMenu(): Open | null {
  return useSyncExternalStore(subscribe, () => open)
}

export function openItemMenu(item: Item, at: At) {
  set({ id: nextId++, item, at })
}

/** Closes that menu, unless another has taken its place; without an id, whichever is open. */
export function closeItemMenu(id?: number) {
  if (id === undefined || open?.id === id) set(null)
}

/** An `onContextMenu` that opens the item's menu, and no menu of what is around it. */
export function itemMenu(item: Item) {
  return (e: MouseEvent) => {
    e.preventDefault()
    e.stopPropagation()
    openItemMenu(item, { x: e.clientX, y: e.clientY })
  }
}
