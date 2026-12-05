// Opening the tag editor from anywhere: a Song page, a row menu, an Album page.
import { createElement } from 'react'
import { openDialog } from '../playlists/store'
import { TagEditor } from './TagEditor'

/** **Edit tags** for one Song or a selection. */
export function editTags(songs: string[]) {
  if (songs.length === 0) return
  openDialog((close) => createElement(TagEditor, { songs, close }))
}

/** **Edit album**: the fields the whole Album shares, saved to every Song on it. */
export function editAlbum(songs: string[]) {
  if (songs.length === 0) return
  openDialog((close) => createElement(TagEditor, { songs, album: true, close }))
}
