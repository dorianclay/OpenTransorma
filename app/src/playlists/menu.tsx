// The menu every Playlist and folder has, wherever it is shown (the sidebar tree,
// the Playlists tab's cards): play, rename, move, export, delete, and for a folder,
// new Playlists and folders inside it.
import { useState } from 'react'
import type { ReactNode } from 'react'
import { useRouter } from '../routes'
import * as playlists from './api'
import type { PlaylistNode } from './api'
import { askName, newPlaylist } from './ask'
import { DeleteFolderDialog, ExportFolderDialog, MoveDialog } from './Dialogs'
import { exportPlaylistTo } from './export'
import { Menu, MenuItem } from './Overlays'
import { deletedToast, openDialog, showToast, useReadOnly } from './store'

type Folder = Extract<PlaylistNode, { type: 'folder' }>
type Playlist = Extract<PlaylistNode, { type: 'playlist' }>
type At = { x: number; y: number }

/** Runs a Playlist action, showing a toast if it fails. */
export async function run(what: string, call: () => Promise<unknown>) {
  try {
    await call()
  } catch (e) {
    showToast(`Couldn't ${what}: ${e}`)
  }
}

/** **New folder** inside `parent` (or at the top level). */
export function newFolder(parent: string | null, then?: () => void) {
  askName('New folder', 'Create', async (name) => {
    await playlists.createFolder(parent, name)
    then?.()
  })
}

async function deletePlaylist(p: Playlist) {
  await run(`delete ${p.name}`, async () => deletedToast(p.name, await playlists.deletePlaylist(p.id)))
}

async function deleteFolder(f: Folder) {
  if (f.children.length === 0) {
    await run(`delete ${f.name}`, async () => deletedToast(f.name, await playlists.deleteFolder(f.id, 'moveContentsOut')))
    return
  }
  openDialog((close) => <DeleteFolderDialog folder={f} close={close} />)
}

/**
 * The menu for one item at a time: `open(node, at)` shows it at a point, and
 * `element` renders it. `onInside(folderId)` is called when something is made inside
 * a folder (the sidebar opens the folder to show it).
 */
export function usePlaylistMenu(
  nodes: PlaylistNode[],
  onInside?: (folder: string) => void,
): { open: (node: PlaylistNode, at: At) => void; element: ReactNode } {
  const readOnly = useReadOnly()
  const { navigate } = useRouter()
  const [menu, setMenu] = useState<{ node: PlaylistNode; at: At } | null>(null)

  function render() {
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
        {item(
          'New Playlist…',
          () => {
            onInside?.(node.id)
            newPlaylist([], node.id, (id) => navigate({ view: 'playlist', id }))
          },
          readOnly,
        )}
        {item('New folder…', () => newFolder(node.id, () => onInside?.(node.id)), readOnly)}
        {item('Rename…', () => askName('Rename folder', 'Rename', (n) => playlists.renameFolder(node.id, n), node.name), readOnly)}
        {item('Move to…', () => openDialog((c) => <MoveDialog item={node} tree={nodes} close={c} />), readOnly)}
        {item('Export…', () => openDialog((c) => <ExportFolderDialog folder={node} close={c} />))}
        {item('Delete…', () => deleteFolder(node), readOnly)}
      </Menu>
    )
  }

  return { open: (node, at) => setMenu({ node, at }), element: render() }
}
