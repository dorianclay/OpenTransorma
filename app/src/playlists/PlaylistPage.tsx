// A Playlist's page. Its Songs are in the Playlist's own hand order, changed by
// dragging; clicking a column sorts the view only, until **Apply this order** makes
// it the hand order (saving the old one for **Restore previous order**). Missing
// Songs keep their place, greyed, and are skipped when played.
import { useCallback, useEffect, useState } from 'react'
import * as api from '../api'
import type { SongRow } from '../api'
import { QueueMenuItems } from '../browse/SongList'
import { addToCrate } from '../crate/addToCrate'
import type { Player } from '../player'
import { useRouter } from '../routes'
import { editTags } from '../tags/open'
import { SongTable } from '../views/SongTable'
import * as playlists from './api'
import type { PlaylistView, Sort, SortColumn } from './api'
import { AddToPlaylistMenu } from './AddToPlaylist'
import { exportPlaylistTo } from './export'
import { Menu, MenuItem } from './Overlays'
import { deletedToast, showToast, useReadOnly } from './store'

type RowMenu = { indexes: number[]; at: { x: number; y: number }; adding: boolean } | null

/** Column clicks cycle: ascending, descending, back to hand order. */
function nextSort(sort: Sort | null, column: SortColumn): Sort | null {
  if (sort?.column !== column) return { column, descending: false }
  return sort.descending ? null : { column, descending: true }
}

export function PlaylistPage({ id, player }: { id: string; player: Player }) {
  const { navigate } = useRouter()
  const readOnly = useReadOnly()
  const [sort, setSort] = useState<Sort | null>(null)
  const [view, setView] = useState<PlaylistView | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [menu, setMenu] = useState<RowMenu>(null)

  const load = useCallback(() => {
    playlists.playlistView(id, sort).then(
      (v) => {
        setView(v)
        setError(null)
      },
      (e) => setError(String(e)),
    )
  }, [id, sort])

  useEffect(() => {
    load()
    const stops = [api.on('playlists-changed', load), api.on('songs-changed', load)]
    return () => stops.forEach((stop) => stop())
  }, [load])

  const entries = view?.entries
  const rowAt = useCallback((i: number): SongRow | undefined => entries?.[i]?.song, [entries])
  const positions = (indexes: number[]) => indexes.flatMap((i) => entries?.[i]?.position ?? [])

  async function run(what: string, call: () => Promise<unknown>) {
    try {
      await call()
    } catch (e) {
      showToast(`Couldn't ${what}: ${e}`)
    }
  }

  const play = (start: number, shuffle: boolean) =>
    run(`play ${view?.name ?? 'the playlist'}`, () => playlists.playPlaylist(id, sort, start, shuffle))

  const remove = (indexes: number[]) => {
    if (readOnly) return
    void run('remove them', () => playlists.removeEntries(id, positions(indexes)))
  }

  if (error && !view) {
    return (
      <section className="page-body">
        <h1 className="page-title">Playlist</h1>
        <p role="alert" className="error">
          {error}
        </p>
      </section>
    )
  }
  if (!view) return <section className="page-body" aria-busy="true" />

  const imported = view.source.startsWith('imported:') ? view.source.slice('imported:'.length) : null
  const missing = view.entries.filter((e) => e.song.status === 'missing').length

  return (
    <section className="page-body files pl-page">
      <header className="pl-head">
        <div className="hero-kind">Playlist</div>
        <h1 className="page-title">{view.name}</h1>
        <div className="muted small">
          {view.folders.map(([, name]) => name).join(' › ')}
          {view.folders.length > 0 && ' · '}
          {view.entries.length} {view.entries.length === 1 ? 'song' : 'songs'}
          {missing > 0 && ` · ${missing} missing`}
          {imported && ` · imported from ${imported}`}
        </div>
        <div className="pl-buttons">
          <button type="button" className="button pl-primary" disabled={!view.entries.length} onClick={() => play(0, false)}>
            Play
          </button>
          <button type="button" className="button" disabled={!view.entries.length} onClick={() => play(0, true)}>
            Shuffle play
          </button>
          <button type="button" className="button" onClick={() => exportPlaylistTo(view)}>
            Export…
          </button>
          <button
            type="button"
            className="button"
            disabled={readOnly}
            onClick={() =>
              run(`delete ${view.name}`, async () => {
                const deleted = await playlists.deletePlaylist(id)
                deletedToast(view.name, deleted)
                navigate({ view: 'playlists' })
              })
            }
          >
            Delete
          </button>
        </div>
        {(sort || view.canRestore) && (
          <div className="pl-order" role="group" aria-label="Order">
            {sort && (
              <>
                <span className="muted small">Sorted in this view only.</span>
                <button
                  type="button"
                  className="button"
                  disabled={readOnly}
                  onClick={() =>
                    run('apply this order', async () => {
                      await playlists.applyOrder(id, sort)
                      setSort(null)
                    })
                  }
                >
                  Apply this order
                </button>
                <button type="button" className="button" onClick={() => setSort(null)}>
                  Show hand order
                </button>
              </>
            )}
            {view.canRestore && (
              <button
                type="button"
                className="button"
                disabled={readOnly}
                onClick={() =>
                  run('restore the previous order', async () => {
                    await playlists.restoreOrder(id)
                    setSort(null)
                  })
                }
              >
                Restore previous order
              </button>
            )}
          </div>
        )}
      </header>

      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}

      {view.entries.length === 0 ? (
        <p className="empty muted">
          This playlist is empty. Add songs with <strong>Add to playlist…</strong> on any song, or drag them onto it
          in the sidebar.
        </p>
      ) : (
        <SongTable
          count={view.entries.length}
          rowAt={rowAt}
          label={view.name}
          currentId={player.nowPlaying?.id ?? null}
          onPlay={(index) => play(index, false)}
          sort={sort}
          onSort={(column) => setSort((s) => nextSort(s, column))}
          onRowMenu={(indexes, at) => setMenu({ indexes, at, adding: false })}
          onDeleteRows={readOnly ? undefined : remove}
          reorder={
            sort || readOnly
              ? undefined
              : {
                  list: `playlist:${id}`,
                  onDrop: (before, indexes) =>
                    void run('move them', () => playlists.moveEntries(id, positions(indexes), before)),
                }
          }
        />
      )}

      {menu &&
        (menu.adding ? (
          <AddToPlaylistMenu
            songs={menu.indexes.flatMap((i) => entries?.[i]?.song.id ?? [])}
            at={menu.at}
            onClose={() => setMenu(null)}
          />
        ) : (
          <Menu at={menu.at} label="Songs" onClose={() => setMenu(null)}>
            <QueueMenuItems
              songs={menu.indexes.flatMap((i) => entries?.[i]?.song.id ?? [])}
              onClose={() => setMenu(null)}
            />
            <MenuItem onSelect={() => setMenu({ ...menu, adding: true })}>Add to playlist…</MenuItem>
            <MenuItem
              onSelect={() => {
                setMenu(null)
                editTags(menu.indexes.flatMap((i) => entries?.[i]?.song.id ?? []))
              }}
            >
              Edit tags…
            </MenuItem>
            <MenuItem
              disabled={readOnly}
              onSelect={() => {
                setMenu(null)
                addToCrate(menu.indexes.flatMap((i) => entries?.[i]?.song.id ?? []))
              }}
            >
              Add to housekeeping crate…
            </MenuItem>
            <MenuItem
              disabled={readOnly}
              onSelect={() => {
                setMenu(null)
                remove(menu.indexes)
              }}
            >
              Remove from playlist
            </MenuItem>
          </Menu>
        ))}
    </section>
  )
}
