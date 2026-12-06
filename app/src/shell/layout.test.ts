// The top bar's, the toasts', the player bar's and the sliders' layout (#126, #158).
// jsdom does no layout, so the stylesheet is checked as text (read from disk: Vitest
// hands CSS imports over empty).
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

describe('Player bar', () => {
  it('gives the seek bar a wide centre column, kept centred between equal sides', () => {
    expect(rule(indexCss, '.player-bar')).toMatch(
      /grid-template-columns:\s*minmax\(0, 1fr\) minmax\(320px, 2fr\) minmax\(0, 1fr\)/,
    )
    const seek = rule(indexCss, '.seek')
    expect(seek).toMatch(/width:\s*100%/)
    expect(seek).toMatch(/max-width:\s*720px/)
  })

  it('shows the artwork bigger, within the bar', () => {
    const art = rule(indexCss, '.player-art')
    const size = Number(/width:\s*(\d+)px/.exec(art)![1])
    expect(size).toBeGreaterThanOrEqual(56)
    expect(size).toBeLessThanOrEqual(64)
    expect(art).toMatch(new RegExp(`height:\\s*${size}px`))
    expect(Number(/height:\s*(\d+)px/.exec(rule(indexCss, '.player-bar'))![1])).toBeGreaterThan(size)
  })
})

describe('Sliders', () => {
  it('draw no thumb, in WebKit, WebView2 and Gecko', () => {
    expect(rule(indexCss, '.range')).toMatch(/appearance:\s*none/)
    const webkit = rule(indexCss, '.range::-webkit-slider-thumb')
    expect(webkit).toMatch(/appearance:\s*none/)
    expect(webkit).toMatch(/width:\s*0/)
    expect(webkit).toMatch(/background:\s*transparent/)
    expect(rule(indexCss, '.range::-moz-range-thumb')).toMatch(/width:\s*0/)
  })

  it('fill the track up to the value', () => {
    for (const track of ['.range::-webkit-slider-runnable-track', '.range::-moz-range-track']) {
      expect(rule(indexCss, track)).toMatch(/linear-gradient\(to right, var\(--accent\) var\(--fill\), var\(--line\) var\(--fill\)\)/)
      expect(rule(indexCss, track)).toMatch(/height:\s*var\(--track\)/)
    }
  })

  it('thicken on hover and focus, and show a focus ring', () => {
    expect(rule(indexCss, '.range')).toMatch(/--track:\s*4px/)
    expect(rule(indexCss, '.range:hover:not(:disabled),\n.range:focus-visible')).toMatch(/--track:\s*6px/)
    // (Its own rule: `rule` would find the selector list above, which ends the same.)
    expect(indexCss).toMatch(/\n\.range:focus-visible \{\n\s*outline:\s*2px solid var\(--accent\)/)
  })
})
