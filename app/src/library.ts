// The open Library as the UI sees it: its status (with prompts to answer), tag
// reading progress, and choosing a Root Folder. The Library itself lives in the
// Rust shell; this only mirrors what it announces.
import { useCallback, useEffect, useState } from 'react'
import { open } from '@tauri-apps/plugin-dialog'
import * as api from './api'
import type { DivergenceAnswer, LeaseChoice, LibraryStatus, TagProgress } from './api'

export type Library = {
  status: LibraryStatus
  /** Tag reading progress while Tags are being read, else null. */
  progress: TagProgress | null
  error: string | null
  /** Ask for a Root Folder and open it; false if the user cancelled. */
  chooseRootFolder: () => Promise<boolean>
  answerLease: (choice: LeaseChoice) => Promise<void>
  answerDivergence: (answer: DivergenceAnswer) => Promise<void>
  /** Look at the whole Root Folder again. */
  rescan: () => Promise<void>
}

export function useLibrary(): Library {
  const [status, setStatus] = useState<LibraryStatus>({ state: 'starting' })
  const [progress, setProgress] = useState<TagProgress | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    const stops = [
      api.on('library-status', setStatus),
      api.on('tag-progress', (p) => setProgress(p.done >= p.total ? null : p)),
    ]
    // Whatever was announced before we started listening.
    api.libraryStatus().then(setStatus, () => {})
    return () => stops.forEach((stop) => stop())
  }, [])

  const chooseRootFolder = useCallback(async () => {
    const picked = await open({ directory: true, multiple: false, title: 'Choose your root folder' })
    if (typeof picked !== 'string') return false
    setError(null)
    try {
      await api.openLibraryFolder(picked)
    } catch (e) {
      setError(String(e))
    }
    return true
  }, [])

  const run = useCallback(async (call: Promise<void>) => {
    try {
      await call
    } catch (e) {
      setError(String(e))
    }
  }, [])

  const answerLease = useCallback((choice: LeaseChoice) => run(api.answerLease(choice)), [run])
  const answerDivergence = useCallback((answer: DivergenceAnswer) => run(api.answerDivergence(answer)), [run])
  const rescan = useCallback(() => run(api.rescan()), [run])

  // Progress only means something while Tags are being read.
  const shown =
    status.state === 'open' && status.activity.kind === 'readingTags' ? (progress ?? status.activity.progress) : null

  return { status, progress: shown, error, chooseRootFolder, answerLease, answerDivergence, rescan }
}
