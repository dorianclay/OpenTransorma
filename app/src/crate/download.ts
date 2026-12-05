// Download & read for the Crate's Not read yet Songs (app/src-tauri/src/download.rs):
// asks first with the count and total size, then the backend downloads and reads one
// file at a time, reporting `download-progress` after each. The state lives outside
// React, so the progress line survives leaving the Crate and coming back.
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { useSyncExternalStore } from 'react'
import { showToast } from '../playlists/store'
import { filesAndSize } from '../tags/api'
import { ask } from './ask'
import { plural } from './kinds'

export type DownloadResult = { type: 'read' } | { type: 'unimportable'; reason: string } | { type: 'notRead'; reason: string }
export type DownloadReport = { song: string; relPath: string; result: DownloadResult }
export type DownloadProgress = {
  total: number
  done: number
  read: number
  unimportable: number
  notRead: DownloadReport[]
  totalBytes: number
  doneBytes: number
  cancelled: boolean
}
export type DownloadSize = { songs: number; bytes: number }

/** `songs` null means every Not read yet Song that isn't dismissed. */
const downloadSize = (songs: string[] | null) => invoke<DownloadSize>('crate_download_size', { songs })
const run = (songs: string[] | null) => invoke<DownloadProgress>('crate_download_and_read', { songs })
const current = () => invoke<DownloadProgress | null>('crate_download_progress')
const cancel = () => invoke<void>('crate_cancel_download')

export type DownloadState = {
  running: boolean
  cancelling: boolean
  progress: DownloadProgress | null
  error: string | null
}

const IDLE: DownloadState = { running: false, cancelling: false, progress: null, error: null }
let state = IDLE
const watchers = new Set<() => void>()
let stopListening: (() => void) | null = null

function set(change: Partial<DownloadState>) {
  state = { ...state, ...change }
  watchers.forEach((notify) => notify())
}

function subscribe(notify: () => void) {
  watchers.add(notify)
  if (!stopListening) {
    let stop: (() => void) | null = null
    let stopped = false
    listen<DownloadProgress>('download-progress', (e) => {
      if (state.running) set({ progress: e.payload })
    }).then(
      (unlisten) => {
        if (stopped) unlisten()
        else stop = unlisten
      },
      () => {},
    )
    stopListening = () => {
      stopped = true
      stop?.()
    }
    // A run started before this page opened.
    Promise.resolve()
      .then(current)
      .then(
        (progress) => {
          if (progress && !state.running) set({ running: true, progress })
        },
        () => {},
      )
  }
  return () => {
    watchers.delete(notify)
    if (watchers.size === 0 && stopListening) {
      stopListening()
      stopListening = null
    }
  }
}

export function useDownload(): DownloadState {
  return useSyncExternalStore(subscribe, () => state)
}

/** Clears the last run's summary. */
export function clearDownloadSummary() {
  if (!state.running) set(IDLE)
}

export function cancelDownload() {
  set({ cancelling: true })
  void cancel().catch(() => {})
}

/** **Download & read** for `songs`, or every Not read yet Song: confirms the count and size first. */
export async function downloadAndRead(songs: string[] | null): Promise<void> {
  if (state.running) return
  let size: DownloadSize
  try {
    size = await downloadSize(songs)
  } catch (e) {
    showToast(`Couldn't get ready to download: ${e}`)
    return
  }
  if (size.songs === 0) {
    showToast('Nothing left to download: those Songs are read already')
    return
  }
  const yes = await ask(
    `Download & read ${plural(size.songs, 'Song')}?`,
    `${filesAndSize(size.songs, size.bytes)} will be downloaded from the cloud, one at a time, and their Tags read.`,
    'Download & read',
  )
  if (!yes || state.running) return
  set({
    running: true,
    cancelling: false,
    error: null,
    progress: { total: size.songs, done: 0, read: 0, unimportable: 0, notRead: [], totalBytes: size.bytes, doneBytes: 0, cancelled: false },
  })
  try {
    const progress = await run(songs)
    set({ running: false, cancelling: false, progress })
  } catch (e) {
    set({ running: false, cancelling: false, error: e instanceof Error ? e.message : String(e) })
  }
}

/** "Read 10 · 1 can't be played · 2 not read: The network connection was lost". */
export function summary(p: DownloadProgress): string {
  const parts = [`Read ${plural(p.read, 'Song')}`]
  if (p.unimportable > 0) parts.push(`${p.unimportable} can't be played (see Problems)`)
  if (p.notRead.length > 0) {
    const reasons = [...new Set(p.notRead.map((r) => (r.result.type === 'notRead' ? r.result.reason : '')))]
    parts.push(`${p.notRead.length} not read${reasons.length === 1 ? `: ${reasons[0]}` : ''}`)
  }
  if (p.cancelled) parts.push(`cancelled with ${p.total - p.done} to go`)
  return parts.join(' · ')
}
