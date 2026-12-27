// The pieces Browse views share: tiles (an Album with its artwork, or an Artist,
// Genre or Style), shelves of tiles, the full-width header every entity page opens
// with, and its Play / Shuffle play / Add to Queue buttons.
import { useRef } from 'react'
import type { ReactNode } from 'react'
import { itemMenu } from '../menus/items'
import type { Item } from '../menus/items'
import { Link } from '../router'
import { useScrollRestore } from '../scroll'
import { Icon } from '../shell/Icon'
import type { PlaySource, Tile } from './api'
import { initials, useArtwork } from './artwork'
import './browse.css'
import { playFrom, queuePage, songCount, tileRoute } from './util'
import type { TileKind } from './util'

/** Artwork, or initials on the warm placeholder when there is none. */
export function Art({ cover, name, className }: { cover: string | null; name: string; className: string }) {
  const url = useArtwork(cover)
  return url ? (
    <img className={className} src={url} alt="" />
  ) : (
    <div className={className} aria-hidden="true">
      {initials(name)}
    </div>
  )
}

export function TileCard({ kind, tile }: { kind: TileKind; tile: Tile }) {
  const sub =
    kind === 'album' ? [tile.albumArtist, tile.year].filter((v) => v !== null && v !== '').join(' · ') : songCount(tile.songs)
  return (
    <Link to={tileRoute(kind, tile)} className={`tile tile-${kind}`} title={tile.name}>
      <Art cover={tile.cover} name={tile.name} className="tile-art" />
      <span className="tile-name ell">{tile.name}</span>
      <span className="tile-sub ell muted">{sub}</span>
    </Link>
  )
}

/** A titled row of tiles. Shows nothing when empty. */
export function Shelf({ title, kind, tiles, empty }: { title: string; kind: TileKind; tiles: Tile[]; empty?: ReactNode }) {
  if (tiles.length === 0 && !empty) return null
  return (
    <section className="shelf" aria-label={title}>
      <h2 className="shelf-title">{title}</h2>
      {tiles.length === 0 ? (
        <p className="muted small">{empty}</p>
      ) : (
        <ShelfRow title={title} kind={kind} tiles={tiles} />
      )}
    </section>
  )
}

/** A shelf's tiles, in one row that scrolls sideways; Back and Forward keep how far. */
function ShelfRow({ title, kind, tiles }: { title: string; kind: TileKind; tiles: Tile[] }) {
  const ref = useRef<HTMLUListElement>(null)
  useScrollRestore(`shelf:${title}`, true, { element: ref })
  return (
    <ul ref={ref} className="shelf-row">
      {tiles.map((t) => (
        <li key={t.key}>
          <TileCard kind={kind} tile={t} />
        </li>
      ))}
    </ul>
  )
}

/** Jump-links as chips (an Album's Artist, a Genre's top Artists). */
export function Chips({ label, kind, tiles }: { label: string; kind: TileKind; tiles: Tile[] }) {
  if (tiles.length === 0) return null
  return (
    <ul className="folder-chips browse-chips" aria-label={label}>
      {tiles.map((t) => (
        <li key={t.key}>
          <Link to={tileRoute(kind, t)} className="chip">
            {t.name}
            <span className="muted small">{t.songs}</span>
          </Link>
        </li>
      ))}
    </ul>
  )
}

/** The full-width header of an entity page. */
export function Hero({
  kind,
  title,
  cover = null,
  meta,
  item,
  children,
}: {
  kind: string
  title: string
  cover?: string | null
  meta?: ReactNode
  /** What the page is about, for the header's menu. */
  item?: Item
  children?: ReactNode
}) {
  return (
    <header className="hero" onContextMenu={item && itemMenu(item)}>
      <Art cover={cover} name={title} className="hero-art" />
      <div className="hero-text">
        <div className="hero-kind">{kind}</div>
        <h1>{title}</h1>
        {meta && <div className="hero-meta">{meta}</div>}
        {children && <div className="hero-buttons">{children}</div>}
      </div>
    </header>
  )
}

/** Play and Shuffle play replace the Queue with the page; Add to Queue appends it. */
export function PlayButtons({ source, what, disabled }: { source: PlaySource; what: string; disabled?: boolean }) {
  return (
    <>
      <button type="button" className="button hero-play" disabled={disabled} onClick={() => playFrom(source, what, 0, false)}>
        <Icon name="play" size={16} />
        Play
      </button>
      <button type="button" className="button hero-shuffle" disabled={disabled} onClick={() => playFrom(source, what, 0, true)}>
        <Icon name="shuffle" size={16} />
        Shuffle play
      </button>
      <button type="button" className="button hero-queue" disabled={disabled} onClick={() => queuePage(source, what)}>
        Add to queue
      </button>
    </>
  )
}

