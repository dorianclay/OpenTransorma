// What the user changed in the tag editor, and the changes a save sends. Only fields
// the user touched are sent; a field that showed ‹keep› is left alone unless typed
// over, and a multi-value field that differs across the selection is changed with
// "add to all" / "remove from all".
import type { EditorField, EditorView, FieldChange } from './api'

/** One field's edit: new values, or values added to / removed from every Song. */
export type FieldEdit = { kind: 'set'; values: string[] } | { kind: 'delta'; add: string[]; remove: string[] }

export type Edits = {
  fields: Record<string, FieldEdit>
  /** Custom fields renamed, in order. */
  renames: { from: string; to: string }[]
}

export const NO_EDITS: Edits = { fields: {}, renames: [] }

/** Shown as these in the editor; any other field is shown by its name. */
export const LABELS: Record<string, string> = {
  TITLE: 'Title',
  ARTIST: 'Artist',
  ALBUM: 'Album',
  ALBUMARTIST: 'Album Artist',
  GENRE: 'Genre',
  STYLE: 'Style',
  DATE: 'Year/Date',
  TRACKNUMBER: 'Track no.',
  TRACKTOTAL: 'Track total',
  DISCNUMBER: 'Disc no.',
  DISCTOTAL: 'Disc total',
  COMPILATION: 'Compilation',
  COMPOSER: 'Composer',
  COMMENT: 'Comment',
  BPM: 'BPM',
  INITIALKEY: 'Key',
  PUBLISHER: 'Label/Publisher',
  ISRC: 'ISRC',
  GROUPING: 'Grouping',
}

/** What *Edit album* edits: the fields the whole Album shares (and the cover). */
export const ALBUM_FIELDS = ['ALBUM', 'ALBUMARTIST', 'DATE', 'GENRE', 'STYLE', 'COMPILATION', 'DISCTOTAL']

const same = (a: string[], b: string[]) => a.length === b.length && a.every((v, i) => v === b[i])
const folded = (v: string) => v.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase().trim()

/** Adds `value` to `list` unless it is already there (compared folded). */
export function withValue(list: string[], value: string): string[] {
  const v = value.trim()
  return !v || list.some((x) => folded(x) === folded(v)) ? list : [...list, v]
}

export function withoutValue(list: string[], value: string): string[] {
  return list.filter((x) => folded(x) !== folded(value))
}

/** A custom field name as the files spell it: upper case, no `=`. */
export function fieldName(name: string): string {
  return name.trim().toUpperCase().replace(/=/g, '')
}

/** The values a field shows now: what the user set, else what the files hold. */
export function shownValues(info: EditorField | undefined, edit: FieldEdit | undefined): string[] | null {
  if (edit?.kind === 'set') return edit.values
  return info?.values ?? (info ? null : [])
}

/** The changes to send for `edits`, against what `view` showed. */
export function changesFor(view: EditorView, edits: Edits): FieldChange[] {
  const byName = new Map(view.fields.map((f) => [f.field, f]))
  const changes: FieldChange[] = []
  for (const { from, to } of edits.renames) {
    if (from !== to) changes.push({ op: 'rename', field: from, to })
  }
  for (const [field, edit] of Object.entries(edits.fields)) {
    const info = byName.get(field)
    if (edit.kind === 'set') {
      const values = edit.values.map((v) => v.trim()).filter(Boolean)
      if (info?.values && same(values, info.values)) continue
      changes.push({ op: 'set', field, values, shown: info?.raw ?? null })
    } else {
      for (const value of edit.add) changes.push({ op: 'add', field, value })
      for (const value of edit.remove) changes.push({ op: 'remove', field, value })
    }
  }
  return changes
}
