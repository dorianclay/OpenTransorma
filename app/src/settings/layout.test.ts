// The Settings page's layout (#121). jsdom does no layout, so the stylesheet is checked
// as text (read from disk: Vitest hands CSS imports over empty).
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'

// Line endings normalized: a Windows checkout has CRLF. (The path goes through a
// parameter: Vite rewrites `new URL('literal', import.meta.url)` into an asset URL.)
const css = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8').replace(/\r\n/g, '\n')
const settingsCss = css('./settings.css')

/** The declarations of the rule whose selector list is exactly `selector`. */
function rule(sheet: string, selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const found = new RegExp(`(?:^|\\n)${escaped}\\s*\\{([^}]*)\\}`).exec(sheet)
  if (!found) throw new Error(`no rule for ${selector}`)
  return found[1]
}

describe('Settings layout', () => {
  it('centers its content in a readable column', () => {
    const settings = rule(settingsCss, '.settings')
    expect(settings).toMatch(/max-width:\s*720px/)
    expect(settings).toMatch(/margin:\s*0 auto/)
    // Nothing narrows the page area itself: the column only caps its own width.
    expect(settings).not.toMatch(/(^|[^-])width:/)
  })
})
