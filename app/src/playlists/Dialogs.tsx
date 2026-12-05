// Dialogs for folder deletion, folder export and moving an item.
import { useState } from 'react'
import * as playlists from './api'
import type { FolderDeletion, PlaylistNode } from './api'
import type { FolderLayout } from './export'
import { exportFolderTo } from './export'
import { Prompt } from './Overlays'
import { deletedToast, showToast } from './store'

type Folder = Extract<PlaylistNode, { type: 'folder' }>

function count(nodes: PlaylistNode[]): { folders: number; playlists: number } {
  return nodes.reduce(
    (n, node) => {
      if (node.type === 'playlist') return { ...n, playlists: n.playlists + 1 }
      const inner = count(node.children)
      return { folders: n.folders + 1 + inner.folders, playlists: n.playlists + inner.playlists }
    },
    { folders: 0, playlists: 0 },
  )
}

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`

/** Deleting a folder with contents: **Move contents out** (the default) or **Delete everything**. */
export function DeleteFolderDialog({ folder, close }: { folder: Folder; close: () => void }) {
  const inside = count(folder.children)
  const parts = [
    inside.playlists > 0 && plural(inside.playlists, 'Playlist', 'Playlists'),
    inside.folders > 0 && plural(inside.folders, 'folder', 'folders'),
  ].filter(Boolean)
  async function remove(how: FolderDeletion) {
    close()
    try {
      deletedToast(folder.name, await playlists.deleteFolder(folder.id, how))
    } catch (e) {
      showToast(`Couldn't delete ${folder.name}: ${e}`)
    }
  }
  return (
    <Prompt
      title={`Delete ${folder.name}?`}
      onCancel={close}
      actions={
        <>
          <button type="button" className="button" onClick={close}>
            Cancel
          </button>
          <button type="button" className="button" onClick={() => remove('deleteEverything')}>
            Delete everything
          </button>
          <button type="button" className="button pl-primary" autoFocus onClick={() => remove('moveContentsOut')}>
            Move contents out
          </button>
        </>
      }
    >
      <p>
        It holds {parts.join(' and ')}. <strong>Move contents out</strong> keeps them, one level up;{' '}
        <strong>Delete everything</strong> deletes them too.
      </p>
    </Prompt>
  )
}

/** Exporting a folder: one file per Playlist, or one combined playlist. */
export function ExportFolderDialog({ folder, close }: { folder: Folder; close: () => void }) {
  const [layout, setLayout] = useState<FolderLayout>('perPlaylist')
  const [keep, setKeep] = useState(false)
  return (
    <Prompt
      title={`Export ${folder.name}`}
      onCancel={close}
      onSubmit={() => {
        close()
        void exportFolderTo(folder, layout, keep)
      }}
      actions={
        <>
          <button type="button" className="button" onClick={close}>
            Cancel
          </button>
          <button type="submit" className="button pl-primary">
            Export…
          </button>
        </>
      }
    >
      <fieldset className="pl-choices">
        <legend className="muted small">As .m3u8 files</legend>
        <label>
          <input
            type="radio"
            name="layout"
            checked={layout === 'perPlaylist'}
            onChange={() => setLayout('perPlaylist')}
          />
          One file per Playlist, in folders like these
        </label>
        <label>
          <input type="radio" name="layout" checked={layout === 'combined'} onChange={() => setLayout('combined')} />
          One combined playlist
        </label>
        <label className="pl-indent">
          <input
            type="checkbox"
            checked={keep}
            disabled={layout !== 'combined'}
            onChange={(e) => setKeep(e.target.checked)}
          />
          Keep duplicates
        </label>
      </fieldset>
    </Prompt>
  )
}

/** Folders an item can move into: every folder but itself and its own. */
function destinations(nodes: PlaylistNode[], skip: string, path: string[] = []): { id: string; label: string }[] {
  return nodes.flatMap((n) =>
    n.type === 'folder' && n.id !== skip
      ? [{ id: n.id, label: [...path, n.name].join(' › ') }, ...destinations(n.children, skip, [...path, n.name])]
      : [],
  )
}

/** **Move to…**: the keyboard way to do what dragging in the sidebar does. */
export function MoveDialog({ item, tree, close }: { item: PlaylistNode; tree: PlaylistNode[]; close: () => void }) {
  const [to, setTo] = useState('')
  const options = destinations(tree, item.id)
  async function move() {
    close()
    const folder = to || null
    try {
      if (item.type === 'folder') await playlists.moveFolder(item.id, folder, Number.MAX_SAFE_INTEGER)
      else await playlists.movePlaylist(item.id, folder, Number.MAX_SAFE_INTEGER)
    } catch (e) {
      showToast(`Couldn't move ${item.name}: ${e}`)
    }
  }
  return (
    <Prompt
      title={`Move ${item.name}`}
      onCancel={close}
      onSubmit={move}
      actions={
        <>
          <button type="button" className="button" onClick={close}>
            Cancel
          </button>
          <button type="submit" className="button pl-primary">
            Move
          </button>
        </>
      }
    >
      <label className="pl-field">
        Into
        <select value={to} onChange={(e) => setTo(e.target.value)}>
          <option value="">Top level</option>
          {options.map((o) => (
            <option key={o.id} value={o.id}>
              {o.label}
            </option>
          ))}
        </select>
      </label>
    </Prompt>
  )
}
