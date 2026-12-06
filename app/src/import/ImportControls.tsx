// The ways in to the Import page (docs/spec/import.md): the Import… buttons, the drop
// area at the top of the Files tab, and the overlay shown while files are dragged over
// the window (the drop itself is handled for the whole window, `useWindowDrop`).
import { useEffect, useState } from 'react'
import { Link } from '../router'
import { useRouter } from '../routes'
import * as api from './api'
import { choose } from './stage'
import './import.css'

/** Import… (files) and Import a folder…, each opening the Import page once files are staged. */
export function ImportButtons({ files = 'Import…', folder = 'Import a folder…' }: { files?: string; folder?: string }) {
  const { navigate } = useRouter()
  async function pick(isFolder: boolean) {
    const report = await choose(isFolder)
    if (report) navigate({ view: 'import' })
  }
  return (
    <>
      <button type="button" className="button" onClick={() => void pick(false)}>
        {files}
      </button>
      <button type="button" className="button" onClick={() => void pick(true)}>
        {folder}
      </button>
    </>
  )
}

/** How many files wait on the Import page, kept up to date. */
function useStagedCount(): number {
  const [count, setCount] = useState(0)
  useEffect(() => {
    const load = () => {
      api.count().then(setCount, () => setCount(0))
    }
    load()
    return api.onEvent('import-changed', load)
  }, [])
  return count
}

/** The Files tab's drop area: drop files or folders here (or anywhere), or choose them. */
export function DropArea() {
  const waiting = useStagedCount()
  const [over, setOver] = useState(false)
  return (
    <div
      className={`import-drop${over ? ' import-drop-over' : ''}`}
      onDragEnter={(e) => e.dataTransfer.types.includes('Files') && setOver(true)}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setOver(false)
      }}
      onDrop={() => setOver(false)}
    >
      <span className="muted">Drop audio files or folders here to import them into your library, or</span>
      <ImportButtons />
      {waiting > 0 && (
        <Link to={{ view: 'import' }} className="import-waiting">
          {waiting === 1 ? '1 file' : `${waiting} files`} waiting to be imported
        </Link>
      )}
    </div>
  )
}

/** Shown over the window while files are dragged over it. */
export function DropOverlay() {
  return (
    <div className="import-overlay" aria-live="polite">
      <div className="import-overlay-box">Drop to prepare these files for import</div>
    </div>
  )
}
