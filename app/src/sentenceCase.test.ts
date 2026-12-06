// Issue #131: the UI writes the kinds of thing (song, album, playlist, queue,
// library…) in lower case mid-sentence: "Add to queue", "3 songs", "Change root
// folder…". The capitalized glossary terms (GLOSSARY.md) stay in docs, comments and
// code. This reads every string literal, template-literal part and JSX text in the
// app's sources (tests apart) and fails on a glossary word capitalized mid-sentence.
/// <reference types="node" />
import { readdirSync, readFileSync } from 'node:fs'
import { dirname, join, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
// Vite's own parser (oxc), which Vite 8 is built on: no extra dependency.
import { parseSync } from 'rolldown/utils'
import { describe, expect, it } from 'vitest'

const WORDS = [
  'Housekeeping Crate',
  'Listening History',
  'Root Folders?',
  'Album Artists?',
  'Library Database',
  'DJ Data',
  'Cloud-only',
  'Unimportable',
  'Recordings?',
  'Separators?',
  'Snapshots?',
  'Libraries',
  'Library',
  'Playlists?',
  'Versions?',
  'Missing',
  'Artists?',
  'Albums?',
  'Facets?',
  'Genres?',
  'Styles?',
  'Queues?',
  'Crates?',
  'Songs?',
  'Plays?',
  'Tags?',
].join('|')

/**
 * A glossary word mid-sentence: after a word (or a comma, colon…) and a space, after
 * an opening parenthesis, or at the start of a piece that continues an expression
 * (`{count} Songs`, `${n} Songs`).
 */
const MID_SENTENCE = new RegExp(`(?:[\\p{L}\\p{N},;:'’&}]\\s+|\\(|^ +)(${WORDS})(?![\\p{L}\\p{N}_-])`, 'gu')

/** Proper names that contain a glossary word: tag values, not prose. */
const ALLOWED = [/Various Artists/]

function capitalizedMidSentence(text: string): string[] {
  return [...text.matchAll(MID_SENTENCE)].map((m) => m[1])
}

type Found = { line: number; text: string; words: string[] }

type Node = { type?: string; start?: number; value?: unknown; [key: string]: unknown }

/** The UI text in a source file: string literals, template-literal parts and JSX text. */
function uiStrings(path: string, src: string): Found[] {
  const { program } = parseSync(path, src)
  const found: Found[] = []
  const lineAt = (offset: number) => src.slice(0, offset).split('\n').length
  const visit = (node: unknown): void => {
    if (Array.isArray(node)) return node.forEach(visit)
    if (!node || typeof node !== 'object') return
    const n = node as Node
    // Module names are not text.
    if (n.type === 'ImportDeclaration' || n.type === 'ExportNamedDeclaration' || n.type === 'ExportAllDeclaration') {
      if (n.type !== 'ExportNamedDeclaration' || !n.declaration) return
    }
    let text: string | null = null
    if (n.type === 'Literal' && typeof n.value === 'string') text = n.value
    else if (n.type === 'JSXText' && typeof n.value === 'string') text = n.value
    else if (n.type === 'TemplateElement') {
      const v = n.value as { cooked: string | null; raw: string }
      text = v.cooked ?? v.raw
    }
    if (text !== null && !ALLOWED.some((a) => a.test(text))) {
      const words = capitalizedMidSentence(text)
      if (words.length > 0) found.push({ line: lineAt(n.start ?? 0), text, words })
    }
    for (const [key, child] of Object.entries(n)) if (key !== 'parent') visit(child)
  }
  visit(program)
  return found
}

// A path, not a URL: jsdom's URL is not the one Node's fileURLToPath takes.
const SRC = dirname(fileURLToPath(import.meta.url)) + sep

function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const path = join(dir, e.name)
    if (e.isDirectory()) return sources(path)
    const isTest = /\.test\.tsx?$|^test-setup\.ts$|^testing\.ts$/.test(e.name)
    return /\.tsx?$/.test(e.name) && !isTest ? [path] : []
  })
}

describe('sentence case in the UI (#131)', () => {
  it('finds a glossary word capitalized mid-sentence, and only there', () => {
    expect(capitalizedMidSentence('Add to Queue')).toEqual(['Queue'])
    expect(capitalizedMidSentence('Change Root Folder…')).toEqual(['Root Folder'])
    expect(capitalizedMidSentence(' Songs')).toEqual(['Songs'])
    expect(capitalizedMidSentence('Bravo (Missing)')).toEqual(['Missing'])
    expect(capitalizedMidSentence('Album Artist')).toEqual(['Artist'])
    expect(capitalizedMidSentence('which isn’t a\n  Separator')).toEqual(['Separator'])
    expect(capitalizedMidSentence('Missing: its file can no longer be found.')).toEqual([])
    expect(capitalizedMidSentence('\n    Songs\n  ')).toEqual([])
    expect(capitalizedMidSentence('Playlists. Songs follow')).toEqual([])
    expect(capitalizedMidSentence('Add to queue')).toEqual([])
    expect(capitalizedMidSentence('MySongs')).toEqual([])
  })

  it('reads string literals, template parts and JSX text, not comments or imports', () => {
    const src = [
      "import { x } from './Song Library'",
      '// the Queue',
      'const a = <p title="the Album">Add to Queue {n} Songs</p>',
      'const b = `${n} Plays in the Library`',
    ].join('\n')
    expect(uiStrings('x.tsx', src).flatMap((f) => f.words)).toEqual(['Album', 'Queue', 'Songs', 'Plays', 'Library'])
  })

  it('the app writes kinds of thing in lower case mid-sentence', () => {
    const files = sources(SRC)
    expect(files.length).toBeGreaterThan(50)
    const offenders = files.flatMap((path) => {
      const src = readFileSync(path, 'utf8').replace(/\r\n/g, '\n')
      return uiStrings(path, src).map((f) => `${path.slice(SRC.length)}:${f.line}: ${f.words.join(', ')} in ${JSON.stringify(f.text)}`)
    })
    expect(offenders).toEqual([])
  })
})
