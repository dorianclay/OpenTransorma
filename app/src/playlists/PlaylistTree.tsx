// The Playlists and Playlist folders of the left sidebar: folders open and close,
// every item has a menu (… button or right-click), Songs dropped on a Playlist are
// added to it, and Playlists and folders are dragged to move them. A folder's
// folders come first, then its Playlists, each in their own order.
import { useState } from 'react'
import type { DragEvent, MouseEvent } from 'react'
import { usePersistentState } from '../persist'
import { Link } from '../router'
import { useRouter } from '../routes'
import { Icon } from '../shell/Icon'
import * as playlists from './api'
import type { PlaylistNode } from './api'
import { addSongsTo, askName, newPlaylist } from './ask'
import { ITEM, SONGS, carries, read, write } from './dnd'
import type { ItemPayload } from './dnd'
import { DeleteFolderDialog, ExportFolderDialog, MoveDialog } from './Dialogs'
import { exportPlaylistTo } from './export'
import { Menu, MenuItem } from './Overlays'
import { deletedToast, openDialog, showToast, usePlaylistTree, useReadOnly } from './store'

type Folder = Extract<PlaylistNode, { type: 'folder' }>
type Playlist = Extract<PlaylistNode, { type: 'playlist' }>
type MenuState = { node: PlaylistNode; at: { x: number; y: number } } | null

const isStrings = (v: unknown): v is string[] => Array.isArray(v) && v.every((x) => typeof x === 'string')

/** Where a dragged item would go. */
type Drop = { id: string; where: 'into' | 'before' }

export function PlaylistTree() {
  const { nodes, error } = usePlaylistTree()
  const readOnly = useReadOnly()
  const { route, navigate } = useRouter()
  const [expanded, setExpanded] = usePersistentState<string[]>('opentransorma.playlists.expanded', [], isStrings)
  const [menu, setMenu] = useState<MenuState>(null)
  const [drop, setDrop] = useState<Drop | null>(null)
  const active = route.view === 'playlist' ? route.id : null

  const toggle = (id: string) => setExpanded((e) => (e.includes(id) ? e.filter((x) => x !== id) : [...e, id]))
  const expand = (id: string | null) => {
    if (id) setExpanded((e) => (e.includes(id) ? e : [...e, id]))
  }

  async function run(what: string, call: () => Promise<unknown>) {
    try {
      await call()
    } catch (e) {
      showToast(`Couldn't ${what}: ${e}`)
    }
  }

  function newFolder(parent: string | null) {
    askName('New folder', 'Create', async (name) => {
      await playlists.createFolder(parent, name)
      expand(parent)
    })
  }

  function newPlaylistIn(folder: string | null) {
    expand(folder)
    newPlaylist([], folder, (id) => navigate({ view: 'playlist', id }))
  }

  async function deletePlaylist(p: Playlist) {
    await run(`delete ${p.name}`, async () => deletedToast(p.name, await playlists.deletePlaylist(p.id)))
  }

  async function deleteFolder(f: Folder) {
    if (f.children.length === 0) {
      await run(`delete ${f.name}`, async () =>
        deletedToast(f.name, await playlists.deleteFolder(f.id, 'moveContentsOut')),
      )
      return
    }
    openDialog((close) => <DeleteFolderDialog folder={f} close={close} />)
  }

  /** Siblings of `id` of one kind, as the tree shows them. */
  function siblingsOf(id: string, kind: PlaylistNode['type']): { parent: string | null; ids: string[] } | null {
    function search(list: PlaylistNode[], parent: string | null): { parent: string | null; ids: string[] } | null {
      if (list.some((n) => n.id === id)) {
        return { parent, ids: list.filter((n) => n.type === kind).map((n) => n.id) }
      }
      for (const n of list) {
        if (n.type === 'folder') {
          const found = search(n.children, n.id)
          if (found) return found
        }
      }
      return null
    }
    return search(nodes, null)
  }

  /** Moves a dragged item next to or into `target`. */
  async function dropItem(item: ItemPayload, target: PlaylistNode | null, where: 'into' | 'before') {
    if (target && item.id === target.id) return
    const move = item.type === 'folder' ? playlists.moveFolder : playlists.movePlaylist
    if (!target) return run('move it', () => move(item.id, null, Number.MAX_SAFE_INTEGER))
    if (where === 'into' && target.type === 'folder') {
      expand(target.id)
      return run('move it', () => move(item.id, target.id, Number.MAX_SAFE_INTEGER))
    }
    // Before `target`, among items of the dragged item's kind.
    const at = siblingsOf(target.id, item.type)
    if (!at || target.type !== item.type) return
    const index = at.ids.filter((x) => x !== item.id).indexOf(target.id)
    return run('move it', () => move(item.id, at.parent, index))
  }

  function onDragOver(e: DragEvent<HTMLElement>, node: PlaylistNode) {
    const songs = carries(e.dataTransfer, SONGS) && node.type === 'playlist'
    const item = carries(e.dataTransfer, ITEM)
    if (readOnly || (!songs && !item)) return
    e.preventDefault()
    e.stopPropagation()
    e.dataTransfer.dropEffect = songs && !item ? 'copy' : 'move'
    let where: Drop['where'] = node.type === 'folder' ? 'into' : 'before'
    if (item && node.type === 'folder') {
      const box = e.currentTarget.getBoundingClientRect()
      if (box.height > 0 && e.clientY < box.top + box.height / 4) where = 'before'
    }
    if (songs && !item) where = 'into'
    setDrop({ id: node.id, where })
  }

  function onDrop(e: DragEvent<HTMLElement>, node: PlaylistNode | null) {
    e.preventDefault()
    e.stopPropagation()
    const where = drop?.where ?? 'into'
    setDrop(null)
    if (readOnly) return
    const item = read<ItemPayload>(e.dataTransfer, ITEM)
    if (item) {
      void dropItem(item, node, where)
      return
    }
    const songs = read<string[]>(e.dataTransfer, SONGS)
    if (songs && node?.type === 'playlist') void addSongsTo(node, songs)
  }

  function renderNode(node: PlaylistNode, depth: number) {
    const dropping = drop?.id === node.id ? drop.where : undefined
    const common = {
      draggable: !readOnly,
      'data-drop': dropping,
      onDragStart: (e: DragEvent<HTMLElement>) => {
        e.stopPropagation()
        write(e.dataTransfer, ITEM, { type: node.type, id: node.id } satisfies ItemPayload)
        e.dataTransfer.effectAllowed = 'move'
      },
      onDragOver: (e: DragEvent<HTMLElement>) => onDragOver(e, node),
      onDragLeave: () => setDrop((d) => (d?.id === node.id ? null : d)),
      onDrop: (e: DragEvent<HTMLElement>) => onDrop(e, node),
      onContextMenu: (e: MouseEvent) => {
        e.preventDefault()
        setMenu({ node, at: { x: e.clientX, y: e.clientY } })
      },
    }
    const more = (
      <button
        type="button"
        className="icon-button pl-more"
        aria-label={`More for ${node.name}`}
        aria-haspopup="menu"
        onClick={(e) => {
          const box = e.currentTarget.getBoundingClientRect()
          setMenu({ node, at: { x: box.left, y: box.bottom } })
        }}
      >
        …
      </button>
    )
    const indent = { paddingLeft: 8 + depth * 14 }
    if (node.type === 'playlist') {
      return (
        <li key={node.id} role="treeitem" aria-level={depth + 1} aria-selected={active === node.id} className="pl-item">
          <div className="pl-row" style={indent} {...common}>
            <Link
              to={{ view: 'playlist', id: node.id }}
              className="pl-name ell"
              aria-current={active === node.id ? 'page' : undefined}
            >
              {node.name}
            </Link>
            <span className="muted small pl-count" aria-label={`${node.songs} Songs`}>
              {node.songs}
            </span>
            {more}
          </div>
        </li>
      )
    }
    const open = expanded.includes(node.id)
    return (
      <li key={node.id} role="treeitem" aria-level={depth + 1} aria-expanded={open} className="pl-item">
        <div className="pl-row" style={indent} {...common}>
          <button
            type="button"
            className="pl-name pl-folder ell"
            aria-label={`${node.name} folder`}
            onClick={() => toggle(node.id)}
          >
            <span className="pl-caret" aria-hidden="true">
              {open ? '▾' : '▸'}
            </span>
            <Icon name="folder" size={15} />
            <span className="ell">{node.name}</span>
          </button>
          {more}
        </div>
        {open && node.children.length > 0 && <ul role="group">{node.children.map((c) => renderNode(c, depth + 1))}</ul>}
      </li>
    )
  }

  function renderMenu() {
    if (!menu) return null
    const { node, at } = menu
    const close = () => setMenu(null)
    const item = (label: string, action: () => void, disabled = false) => (
      <MenuItem
        disabled={disabled}
        onSelect={() => {
          close()
          action()
        }}
      >
        {label}
      </MenuItem>
    )
    if (node.type === 'playlist') {
      return (
        <Menu at={at} label={node.name} onClose={close}>
          {item('Play', () => run(`play ${node.name}`, () => playlists.playPlaylist(node.id, null, 0, false)))}
          {item('Shuffle play', () => run(`play ${node.name}`, () => playlists.playPlaylist(node.id, null, 0, true)))}
          {item('Rename…', () => askName('Rename Playlist', 'Rename', (n) => playlists.renamePlaylist(node.id, n), node.name), readOnly)}
          {item('Move to…', () => openDialog((c) => <MoveDialog item={node} tree={nodes} close={c} />), readOnly)}
          {item('Export…', () => exportPlaylistTo(node))}
          {item('Delete', () => deletePlaylist(node), readOnly)}
        </Menu>
      )
    }
    return (
      <Menu at={at} label={node.name} onClose={close}>
        {item('Play', () => run(`play ${node.name}`, () => playlists.playFolder(node.id, false)))}
        {item('Shuffle play', () => run(`play ${node.name}`, () => playlists.playFolder(node.id, true)))}
        {item('New Playlist…', () => newPlaylistIn(node.id), readOnly)}
        {item('New folder…', () => newFolder(node.id), readOnly)}
        {item('Rename…', () => askName('Rename folder', 'Rename', (n) => playlists.renameFolder(node.id, n), node.name), readOnly)}
        {item('Move to…', () => openDialog((c) => <MoveDialog item={node} tree={nodes} close={c} />), readOnly)}
        {item('Export…', () => openDialog((c) => <ExportFolderDialog folder={node} close={c} />))}
        {item('Delete…', () => deleteFolder(node), readOnly)}
      </Menu>
    )
  }

  return (
    <div className="pl-tree">
      <div className="pl-actions">
        <button type="button" className="button" disabled={readOnly} onClick={() => newPlaylistIn(null)}>
          New Playlist
        </button>
        <button type="button" className="button" disabled={readOnly} onClick={() => newFolder(null)}>
          New folder
        </button>
      </div>
      {error && (
        <p role="alert" className="error small">
          {error}
        </p>
      )}
      <div
        className="pl-root"
        data-drop={drop?.id === '' ? 'into' : undefined}
        onDragOver={(e) => {
          if (readOnly || !carries(e.dataTransfer, ITEM)) return
          e.preventDefault()
          setDrop({ id: '', where: 'into' })
        }}
        onDrop={(e) => onDrop(e, null)}
      >
        {nodes.length === 0 ? (
          <p className="muted small">No Playlists yet.</p>
        ) : (
          <ul role="tree" aria-label="Playlists">
            {nodes.map((n) => renderNode(n, 0))}
          </ul>
        )}
      </div>
      {renderMenu()}
    </div>
  )
}
