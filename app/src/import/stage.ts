// Getting files onto the Import page (docs/spec/import.md): dropped anywhere on the
// window, or chosen with Import…. Staging only reads them; nothing enters the library
// until Import.
//
// The window keeps the webview's own (HTML5) drag and drop, which Playlists need, so a
// drop arrives as a browser drop. Its paths come from the system where it tells them
// (macOS: the drag pasteboard, read by `import_dropped_paths`); elsewhere the files'
// contents are sent instead, folders read through the browser's entries, and those
// files have no original to move to the Trash later.
import { useEffect, useRef, useState } from 'react'
import { open } from '@tauri-apps/plugin-dialog'
import { showToast } from '../playlists/store'
import { useRouter } from '../routes'
import * as api from './api'
import type { AddReport, ImportReport } from './api'

/** The extensions the scan takes as audio (docs/spec/scanning.md). */
export const AUDIO_EXTENSIONS = ['mp3', 'm4a', 'mp4', 'aac', 'alac', 'flac', 'ogg', 'oga', 'opus', 'wav', 'aif', 'aiff']

export const isAudioName = (name: string) => AUDIO_EXTENSIONS.includes(name.split('.').pop()?.toLowerCase() ?? '')

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`

const NOTHING: AddReport = { added: [], already: 0, inRootFolder: 0, notAudio: 0, failed: [] }

export function mergeReports(a: AddReport, b: AddReport): AddReport {
  return {
    added: [...a.added, ...b.added],
    already: a.already + b.already,
    inRootFolder: a.inRootFolder + b.inRootFolder,
    notAudio: a.notAudio + b.notAudio,
    failed: [...a.failed, ...b.failed],
  }
}

/** "3 files ready to import · 1 already there · 2 aren't audio files". */
export function addedText(r: AddReport): string {
  const parts: string[] = []
  parts.push(r.added.length ? `${plural(r.added.length, 'file')} ready to import` : 'No new files to import')
  if (r.already) parts.push(`${r.already} already waiting`)
  if (r.inRootFolder) parts.push(`${r.inRootFolder} already in your library's folder`)
  if (r.notAudio) parts.push(`${plural(r.notAudio, 'file')} ${r.notAudio === 1 ? "isn't" : "aren't"} audio`)
  if (r.failed.length) {
    const reasons = [...new Set(r.failed.map((f) => f.reason))]
    parts.push(`${r.failed.length} couldn't be read${reasons.length === 1 ? `: ${reasons[0]}` : ''}`)
  }
  return parts.join(' · ')
}

/** Stages files and folders by path, then says what happened. */
export async function stagePaths(paths: string[]): Promise<AddReport | null> {
  if (paths.length === 0) return null
  try {
    const report = await api.add(paths)
    showToast(addedText(report))
    return report
  } catch (e) {
    showToast(`Couldn't add the files: ${e}`)
    return null
  }
}

/** **Import…**: choose audio files (`folder`: a folder, searched to any depth). */
export async function choose(folder: boolean): Promise<AddReport | null> {
  const picked = await open(
    folder
      ? { directory: true, multiple: true, title: 'Choose folders to import' }
      : {
          directory: false,
          multiple: true,
          title: 'Choose files to import',
          filters: [{ name: 'Audio files', extensions: AUDIO_EXTENSIONS }],
        },
  )
  const paths = picked === null ? [] : Array.isArray(picked) ? picked : [picked]
  return stagePaths(paths)
}

/** Whether a drag carries files from outside (not Songs or Playlists being moved). */
export function carriesFiles(data: DataTransfer | null): boolean {
  return !!data && Array.from(data.types).includes('Files')
}

type Entry = { isFile: boolean; isDirectory: boolean; name: string }
type FileEntry = Entry & { file: (ok: (f: File) => void, fail: (e: unknown) => void) => void }
type DirEntry = Entry & {
  createReader: () => { readEntries: (ok: (e: Entry[]) => void, fail: (e: unknown) => void) => void }
}

/** Every audio file in a dropped folder entry, to any depth (hidden ones skipped). */
async function filesIn(entry: Entry): Promise<File[]> {
  if (entry.name.startsWith('.')) return []
  if (entry.isFile) {
    if (!isAudioName(entry.name)) return []
    return [await new Promise<File>((ok, fail) => (entry as FileEntry).file(ok, fail))]
  }
  if (!entry.isDirectory) return []
  const reader = (entry as DirEntry).createReader()
  const children: Entry[] = []
  // readEntries gives a batch at a time, then an empty one.
  for (;;) {
    const batch = await new Promise<Entry[]>((ok, fail) => reader.readEntries(ok, fail))
    if (batch.length === 0) break
    children.push(...batch)
  }
  const nested = await Promise.all(children.map(filesIn))
  return nested.flat()
}

/** What a drop brought, captured while the drop event lasts (its data goes after). */
export type Dropped = { names: string[]; files: File[]; entries: (Entry | null)[] }

export function captureDrop(data: DataTransfer): Dropped {
  const files = Array.from(data.files)
  const items = Array.from(data.items ?? []).filter((i) => i.kind === 'file')
  const entries = items.map((i) => (i.webkitGetAsEntry?.() as Entry | null | undefined) ?? null)
  return { names: files.map((f) => f.name), files, entries }
}

/** Stages what was dropped: by path where the system tells, else by contents. */
export async function stageDrop(dropped: Dropped): Promise<AddReport | null> {
  if (dropped.names.length === 0) return null
  const paths = await api.droppedPaths(dropped.names).catch(() => null)
  if (paths) return stagePaths(paths)
  let files: File[] = []
  if (dropped.entries.length === dropped.files.length && dropped.entries.every((e) => e)) {
    files = (await Promise.all(dropped.entries.map((e) => filesIn(e as Entry)))).flat()
  } else {
    files = dropped.files.filter((f) => isAudioName(f.name))
  }
  if (files.length === 0) {
    showToast('No audio files were dropped')
    return NOTHING
  }
  let report = NOTHING
  for (const file of files) {
    try {
      report = mergeReports(report, await api.addContents(file.name, await file.arrayBuffer()))
    } catch (e) {
      report = mergeReports(report, { ...NOTHING, failed: [{ path: file.name, reason: String(e) }] })
    }
  }
  showToast(addedText(report))
  return report
}

/**
 * Files dropped anywhere on the window go to the Import page. Returns whether files are
 * being dragged over the window, for the overlay that says so. Drags of Songs and
 * Playlists inside the app carry no files and are left alone.
 */
export function useWindowDrop(): boolean {
  const { navigate } = useRouter()
  const [over, setOver] = useState(false)
  const depth = useRef(0)
  useEffect(() => {
    function onEnter(e: DragEvent) {
      if (!carriesFiles(e.dataTransfer)) return
      depth.current += 1
      setOver(true)
    }
    function onOver(e: DragEvent) {
      if (!carriesFiles(e.dataTransfer)) return
      // Without this the webview would open the file itself.
      e.preventDefault()
      if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy'
    }
    function onLeave(e: DragEvent) {
      if (!carriesFiles(e.dataTransfer)) return
      depth.current = Math.max(0, depth.current - 1)
      if (depth.current === 0) setOver(false)
    }
    function onDrop(e: DragEvent) {
      if (!carriesFiles(e.dataTransfer) || !e.dataTransfer) return
      e.preventDefault()
      depth.current = 0
      setOver(false)
      const dropped = captureDrop(e.dataTransfer)
      navigate({ view: 'import' })
      void stageDrop(dropped)
    }
    window.addEventListener('dragenter', onEnter)
    window.addEventListener('dragover', onOver)
    window.addEventListener('dragleave', onLeave)
    window.addEventListener('drop', onDrop)
    return () => {
      window.removeEventListener('dragenter', onEnter)
      window.removeEventListener('dragover', onOver)
      window.removeEventListener('dragleave', onLeave)
      window.removeEventListener('drop', onDrop)
    }
  }, [navigate])
  return over
}

/** "8 imported · 2 skipped · 1 failed: reason". */
export function reportText(r: ImportReport): string {
  const parts = [`${r.imported.length} imported`]
  const converted = r.imported.filter((i) => i.converted).length
  if (converted) parts.push(`${converted} converted`)
  const replaced = r.imported.filter((i) => i.replaced).length
  if (replaced) parts.push(`${replaced} replaced older copies`)
  if (r.skipped.length) parts.push(`${r.skipped.length} skipped`)
  if (r.failed.length) {
    const reasons = [...new Set(r.failed.map((f) => f.reason))]
    parts.push(`${r.failed.length} failed${reasons.length === 1 ? `: ${reasons[0]}` : ''}`)
  }
  if (r.cancelled) parts.push('cancelled')
  return parts.join(' · ')
}
