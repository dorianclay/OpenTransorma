// The Playlists tab: a folder's Playlists and folders (the top level's to start
// with) as cards in the same responsive grid as the Albums grid. A Playlist's card
// shows a collage of its first Albums' covers; a folder's opens the folder. Every
// card has the menu its sidebar item has (… button or right-click).
import { useCallback, useMemo, useRef, useState } from 'react'
import type { MouseEvent } from 'react'
import { Art } from '../browse/tiles'
import { VirtualGrid } from '../browse/grid'
import { songCount } from '../browse/util'
import { Link } from '../router'
import { useRouter } from '../routes'
import { Icon } from '../shell/Icon'
import * as playlists from './api'
import type { PlaylistNode } from './api'
import { newPlaylist } from './ask'
import { newFolder, usePlaylistMenu } from './menu'
import { folderPath, folderTotals, usePlaylistTree, useReadOnly } from './store'
import './playlists.css'

/**
 * Cover Songs by Playlist id, asked for only for the cards in view. When the tree is
 * read again (Playlists or Songs changed), they are asked for again as cards show,
 * and the old ones are kept until the answer comes.
 */
function useCovers(nodes: PlaylistNode[]) {
  const [covers, setCovers] = useState<ReadonlyMap<string, string[]>>(new Map())
  // What was asked for since the tree was last read.
  const asked = useRef<{ nodes: PlaylistNode[]; ids: Set<string> }>({ nodes, ids: new Set() })
  const need = useCallback(
    (ids: string[]) => {
      if (asked.current.nodes !== nodes) asked.current = { nodes, ids: new Set() }
      const batch = asked.current.ids
      const missing = ids.filter((id) => !batch.has(id))
      if (missing.length === 0) return
      missing.forEach((id) => batch.add(id))
      playlists.playlistCovers(missing).then(
        (found) =>
          setCovers((old) => {
            const next = new Map(old)
            for (const { id, covers } of found ?? []) next.set(id, covers)
            return next
          }),
        () => missing.forEach((id) => batch.delete(id)),
      )
    },
    [nodes],
  )
  return { covers, need }
}

/** The Playlists tab, showing `folder` (null: the top level). */
export function PlaylistCards({ folder }: { folder: string | null }) {
  const { nodes, error } = usePlaylistTree()
  const readOnly = useReadOnly()
  const { navigate } = useRouter()
  const path = useMemo(() => (folder ? folderPath(nodes, folder) : []), [nodes, folder])
  const here = path && path.length > 0 ? path[path.length - 1] : null
  const items = useMemo(() => (folder ? (here?.children ?? []) : nodes), [folder, here, nodes])
  const { covers, need } = useCovers(nodes)
  const menu = usePlaylistMenu(nodes)

  const onRange = useCallback(
    (first: number, last: number) =>
      need(items.slice(first, last + 1).flatMap((n) => (n.type === 'playlist' ? [n.id] : []))),
    [items, need],
  )

  return (
    <section className="page-body files">
      {path && path.length > 0 && (
        <nav className="crumbs" aria-label="Folders">
          <Link to={{ view: 'playlists' }} className="jump">
            Playlists
          </Link>
          {path.slice(0, -1).map((f) => (
            <span key={f.id}>
              {' › '}
              <Link to={{ view: 'playlists', folder: f.id }} className="jump">
                {f.name}
              </Link>
            </span>
          ))}
        </nav>
      )}
      <div className="files-head">
        <h1 className="page-title">{here ? here.name : 'Playlists'}</h1>
        <button
          type="button"
          className="button"
          disabled={readOnly || (folder !== null && !here)}
          onClick={() => newPlaylist([], here?.id ?? null, (id) => navigate({ view: 'playlist', id }))}
        >
          New Playlist
        </button>
        <button
          type="button"
          className="button"
          disabled={readOnly || (folder !== null && !here)}
          onClick={() => newFolder(here?.id ?? null)}
        >
          New folder
        </button>
      </div>
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      {folder !== null && !path ? (
        <p className="empty muted">This folder no longer exists.</p>
      ) : items.length === 0 ? (
        <p className="empty muted">{here ? 'This folder is empty.' : 'No Playlists yet.'}</p>
      ) : (
        <VirtualGrid
          label={here ? here.name : 'Playlists'}
          count={items.length}
          onRange={onRange}
          item={(i) => <PlaylistCard node={items[i]} covers={covers.get(items[i].id)} onMenu={menu.open} />}
        />
      )}
      {menu.element}
    </section>
  )
}

function PlaylistCard({
  node,
  covers,
  onMenu,
}: {
  node: PlaylistNode
  covers: string[] | undefined
  onMenu: (node: PlaylistNode, at: { x: number; y: number }) => void
}) {
  let sub: string
  if (node.type === 'playlist') sub = songCount(node.songs)
  else {
    const totals = folderTotals(node)
    sub = `${totals.playlists} ${totals.playlists === 1 ? 'Playlist' : 'Playlists'} · ${songCount(totals.songs)}`
  }
  return (
    <div
      className="pl-card"
      onContextMenu={(e: MouseEvent) => {
        e.preventDefault()
        onMenu(node, { x: e.clientX, y: e.clientY })
      }}
    >
      <Link
        to={node.type === 'playlist' ? { view: 'playlist', id: node.id } : { view: 'playlists', folder: node.id }}
        className={`tile tile-${node.type}`}
        title={node.name}
      >
        {node.type === 'playlist' ? (
          <Collage covers={covers ?? []} name={node.name} />
        ) : (
          <div className="tile-art pl-folder-art" aria-hidden="true">
            <Icon name="folder" size={56} />
          </div>
        )}
        <span className="tile-name ell">{node.name}</span>
        <span className="tile-sub ell muted">{sub}</span>
      </Link>
      <button
        type="button"
        className="icon-button pl-card-more"
        aria-label={`More for ${node.name}`}
        aria-haspopup="menu"
        onClick={(e) => {
          const box = e.currentTarget.getBoundingClientRect()
          onMenu(node, { x: box.left, y: box.bottom })
        }}
      >
        …
      </button>
    </div>
  )
}

/** Four covers as a 2×2 collage; fewer, the first alone; none, initials. */
function Collage({ covers, name }: { covers: string[]; name: string }) {
  if (covers.length < 4) return <Art cover={covers[0] ?? null} name={name} className="tile-art" />
  return (
    <div className="tile-art pl-collage" data-testid="collage" aria-hidden="true">
      {covers.slice(0, 4).map((c) => (
        <Art key={c} cover={c} name="" className="pl-collage-cell" />
      ))}
    </div>
  )
}
