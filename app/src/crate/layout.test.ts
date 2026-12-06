// Issue #145: a Crate row's action buttons stay at its right edge whatever the
// text beside them. jsdom does no layout, so the stylesheet is checked as text
// (read from disk: Vitest hands CSS imports over empty).
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'

// Line endings normalized: a Windows checkout has CRLF.
const css = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8').replace(/\r\n/g, '\n')
const crateCss = css('./crate.css')

/** The declarations of the rule whose selector list is exactly `selector`. */
function rule(selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const found = new RegExp(`(?:^|\\n)${escaped}\\s*\\{([^}]*)\\}`).exec(crateCss)
  if (!found) throw new Error(`no rule for ${selector}`)
  return found[1]
}

describe('Crate action buttons', () => {
  it('the text column takes the free width, so the buttons do not follow the text', () => {
    expect(rule('.crate-body')).toMatch(/flex:\s*1;/)
    expect(rule('.crate-body')).toMatch(/min-width:\s*0;/)
  })

  it('the buttons keep their size and sit at the right edge', () => {
    expect(rule('.crate-actions')).toMatch(/flex:\s*none;/)
    expect(rule('.crate-actions')).toMatch(/margin-left:\s*auto;/)
  })

  it('a long Song name or path cannot push a Song row\'s buttons', () => {
    expect(rule('.crate-suggest-song-head')).toMatch(/grid-template-columns:\s*minmax\(0, 1fr\) auto;/)
  })
})

describe('Suggested cover preview', () => {
  it('widens its dialog so the cover never runs past the edge', () => {
    expect(rule('.prompt:has(.crate-suggest-cover-large)')).toMatch(/max-width:\s*min\(688px, 92vw\);/)
  })

  it('scales the cover to a large size that fits the window, keeping its proportions', () => {
    const large = rule('.crate-suggest-cover-large')
    expect(large).toMatch(/width:\s*min\(640px, 84vw, 68vh\);/)
    expect(large).toMatch(/max-height:\s*68vh;/)
    expect(large).toMatch(/object-fit:\s*contain;/)
  })
})
