// The top bar's and the toasts' layout (#126). jsdom does no layout, so the stylesheet
// is checked as text (read from disk: Vitest hands CSS imports over empty).
/// <reference types="node" />
import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'

// Line endings normalized: a Windows checkout has CRLF. (The path goes through a
// parameter: Vite rewrites `new URL('literal', import.meta.url)` into an asset URL.)
const css = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8').replace(/\r\n/g, '\n')
const indexCss = css('../index.css')

/** The declarations of the rule whose selector list is exactly `selector`. */
function rule(sheet: string, selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const found = new RegExp(`(?:^|\\n)${escaped}\\s*\\{([^}]*)\\}`).exec(sheet)
  if (!found) throw new Error(`no rule for ${selector}`)
  return found[1]
}

describe('Top bar layout', () => {
  it('lets the search box take all the width between the button groups', () => {
    expect(rule(indexCss, '.topbar')).toMatch(/display:\s*flex/)
    const search = rule(indexCss, '.topbar > .search')
    expect(search).toMatch(/flex:\s*1/)
    expect(search).toMatch(/min-width:\s*0/)
    expect(search).not.toMatch(/max-width/)
  })

  it('spaces the left and right buttons alike', () => {
    const groups = rule(indexCss, '.topbar-start,\n.topbar-end')
    expect(groups).toMatch(/gap:\s*8px/)
    expect(groups).toMatch(/flex:\s*none/)
  })
})

describe('Toasts', () => {
  it('float over the page, so a notice never shifts it', () => {
    expect(rule(indexCss, '.toasts')).toMatch(/position:\s*fixed/)
  })
})
