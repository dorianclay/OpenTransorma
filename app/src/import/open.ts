// Opening the tag editor on files staged for import (docs/spec/import.md): the same
// editor as for Songs, reading and saving the staged files' own copies.
import { createElement } from 'react'
import { openDialog } from '../playlists/store'
import { TagEditor } from '../tags/TagEditor'
import type { EditorBackend } from '../tags/TagEditor'
import * as api from './api'

/** The tag editor, working on staged files. */
export const STAGED: EditorBackend = {
  editorView: api.editorView,
  save: (request, cover) => api.save(request, cover),
  staged: true,
}

export function editStaged(files: string[]) {
  if (files.length === 0) return
  openDialog((close) => createElement(TagEditor, { songs: files, close, backend: STAGED }))
}
