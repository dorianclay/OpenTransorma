// **Info** on an Album, Artist, Genre or Style: what the Library Database knows about
// its Songs, summed up. Read-only, and never reads (or downloads) a file.
import { useEffect, useState } from 'react'
import type { ReactNode } from 'react'
import * as browse from '../browse/api'
import type { EntityInfo, Names } from '../browse/api'
import { formatDuration } from '../format'
import { Prompt } from '../playlists/Overlays'
import type { Entity } from './items'

const KIND: Record<Entity['kind'], string> = { album: 'Album', artist: 'Artist', genre: 'Genre', style: 'Style' }

const date = (ms: number) =>
  new Date(ms).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' })

/** One value, or the first and last when they differ. */
const range = (from: string, to: string) => (from === to ? from : `${from} – ${to}`)

const names = ({ names, more }: Names) => names.join(', ') + (more > 0 ? ` and ${more.toLocaleString()} more` : '')

function facts(info: EntityInfo): [string, ReactNode][] {
  const { firstYear, lastYear, genres, styles, formats, folders } = info
  const all: [string, ReactNode][] = [
    ['Songs', info.songs.toLocaleString()],
    ['Total length', info.durationMs > 0 ? formatDuration(info.durationMs) : 'Unknown'],
  ]
  if (firstYear !== null && lastYear !== null) {
    all.push([firstYear === lastYear ? 'Year' : 'Years', range(String(firstYear), String(lastYear))])
  }
  if (genres.names.length > 0) all.push([genres.names.length === 1 ? 'Genre' : 'Genres', names(genres)])
  if (styles.names.length > 0) all.push([styles.names.length === 1 ? 'Style' : 'Styles', names(styles)])
  all.push(
    ['Play count', info.plays.toLocaleString()],
    ['Last played', info.lastPlayedAt === null ? 'Never' : date(info.lastPlayedAt)],
    ['Date added', range(date(info.firstAddedAt), date(info.lastAddedAt))],
    [
      formats.length === 1 ? 'File format' : 'File formats',
      formats.length === 1 ? formats[0].name : formats.map((f) => `${f.name} (${f.songs.toLocaleString()})`).join(', '),
    ],
  )
  if (folders.length > 0) {
    all.push([
      folders.length === 1 ? 'Folder' : 'Folders',
      folders.map((f) => <div key={f}>{f === '' ? 'The root folder' : f}</div>),
    ])
  }
  return all
}

export function InfoDialog({ entity, close }: { entity: Entity; close: () => void }) {
  const [info, setInfo] = useState<EntityInfo | null>(null)
  const [problem, setProblem] = useState<string | null>(null)
  useEffect(() => {
    let live = true
    const read = async () => {
      const source = await browse.resolve(entity)
      return source && browse.info(source)
    }
    read().then(
      (found) => {
        if (!live) return
        if (found) setInfo(found)
        else setProblem(`No songs in your library have this ${entity.kind} any more.`)
      },
      (e) => live && setProblem(String(e)),
    )
    return () => {
      live = false
    }
  }, [entity])

  return (
    <Prompt
      title={entity.kind === 'album' ? entity.title : entity.name}
      onCancel={close}
      actions={
        <button type="button" className="button" autoFocus onClick={close}>
          Close
        </button>
      }
    >
      <p className="small muted">
        {KIND[entity.kind]}
        {entity.kind === 'album' && ` by ${entity.artist}`}
      </p>
      {problem ? (
        <p role="alert" className="error">
          {problem}
        </p>
      ) : info ? (
        <dl className="song-facts">
          {facts(info).map(([label, value]) => (
            <div key={label}>
              <dt>{label}</dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
      ) : (
        <p className="muted">Loading…</p>
      )}
    </Prompt>
  )
}
