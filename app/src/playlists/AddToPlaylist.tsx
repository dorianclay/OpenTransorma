// "Add to Playlist…": recent Playlists, a filter to reach any other, and New
// Playlist. Used by every Song list's row menu.
import { useEffect, useMemo, useState } from 'react'
import * as playlists from './api'
import { addSongsTo, newPlaylist } from './ask'
import { Menu, MenuItem } from './Overlays'
import type { FlatPlaylist } from './store'
import { flatten, recentPlaylists } from './store'

const SHOWN = 8

export function AddToPlaylistMenu({
  songs,
  at,
  onClose,
}: {
  songs: string[]
  at: { x: number; y: number }
  onClose: () => void
}) {
  const [all, setAll] = useState<FlatPlaylist[] | null>(null)
  const [filter, setFilter] = useState('')
  useEffect(() => {
    playlists.playlistTree().then(
      (tree) => setAll(flatten(tree ?? [])),
      () => setAll([]),
    )
  }, [])

  const shown = useMemo(() => {
    if (!all) return []
    const q = filter.trim().toLowerCase()
    if (q) return all.filter((p) => p.name.toLowerCase().includes(q)).slice(0, SHOWN)
    const byId = new Map(all.map((p) => [p.id, p]))
    const recent = recentPlaylists()
      .map((id) => byId.get(id))
      .filter((p): p is FlatPlaylist => p !== undefined)
    return recent.length > 0 ? recent : all.slice(0, SHOWN)
  }, [all, filter])

  function pick(p: FlatPlaylist) {
    onClose()
    void addSongsTo(p, songs)
  }

  return (
    <Menu at={at} label="Add to Playlist" onClose={onClose} role="dialog">
      <div className="pl-menu-heading">
        Add {songs.length === 1 ? 'Song' : `${songs.length} Songs`} to Playlist
      </div>
      <input
        className="pl-menu-filter"
        aria-label="Find a Playlist"
        placeholder="Find a Playlist…"
        value={filter}
        onChange={(e) => setFilter(e.target.value)}
      />
      <div role="menu" aria-label={filter.trim() ? 'Matching Playlists' : 'Recent Playlists'}>
        {all === null ? (
          <div className="pl-menu-note muted">Loading…</div>
        ) : shown.length === 0 && all.length > 0 ? (
          <div className="pl-menu-note muted">No Playlist matches.</div>
        ) : (
          shown.map((p) => (
            <MenuItem key={p.id} onSelect={() => pick(p)}>
              <span className="ell">{p.name}</span>
              {p.path.length > 0 && <span className="muted small ell"> {p.path.join(' › ')}</span>}
            </MenuItem>
          ))
        )}
        <MenuItem
          onSelect={() => {
            onClose()
            newPlaylist(songs)
          }}
        >
          New Playlist…
        </MenuItem>
      </div>
    </Menu>
  )
}
