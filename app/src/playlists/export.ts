// Export to .m3u8: ask where, then write. Paths inside are relative to where the
// file is saved.
import { open, save } from '@tauri-apps/plugin-dialog'
import * as playlists from './api'
import { showToast } from './store'

const M3U8 = [{ name: 'Playlist', extensions: ['m3u8'] }]

/** A default file name: characters no OS allows become `_`. */
export function fileName(name: string): string {
  // oxlint-disable-next-line no-control-regex
  const cleaned = name.replace(/[/\\:*?"<>|\u0000-\u001f]/g, '_').trim()
  return cleaned || 'Untitled'
}

export async function exportPlaylistTo(p: { id: string; name: string }) {
  const path = await save({ title: `Export ${p.name}`, defaultPath: `${fileName(p.name)}.m3u8`, filters: M3U8 })
  if (!path) return
  try {
    await playlists.exportPlaylist(p.id, path)
    showToast(`Exported ${p.name}`)
  } catch (e) {
    showToast(`Couldn't export ${p.name}: ${e}`)
  }
}

export type FolderLayout = 'perPlaylist' | 'combined'

export async function exportFolderTo(f: { id: string; name: string }, layout: FolderLayout, keepDuplicates: boolean) {
  try {
    if (layout === 'perPlaylist') {
      const dir = await open({ directory: true, multiple: false, title: `Export ${f.name} into…` })
      if (typeof dir !== 'string') return
      const written = await playlists.exportFolder(f.id, dir)
      showToast(`Exported ${f.name} to ${written}`)
    } else {
      const path = await save({ title: `Export ${f.name}`, defaultPath: `${fileName(f.name)}.m3u8`, filters: M3U8 })
      if (!path) return
      await playlists.exportFolderCombined(f.id, path, keepDuplicates)
      showToast(`Exported ${f.name}`)
    }
  } catch (e) {
    showToast(`Couldn't export ${f.name}: ${e}`)
  }
}
