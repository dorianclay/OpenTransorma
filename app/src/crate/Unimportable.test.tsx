import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'
import type { SongRow } from '../api'
import { RouterProvider } from '../router'
import type { Item, UnimportableCause } from './api'
import { ItemRow } from './Rows'
import type { Fix } from './Rows'
import { EXPLANATIONS, UNKNOWN } from './unimportable'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(async () => null) }))
vi.mock('@tauri-apps/api/event', () => ({ listen: async () => () => {} }))
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }))

const SONG: SongRow = {
  id: 'u',
  relPath: 'Album/01 Broken.mp3',
  title: null,
  artist: null,
  album: null,
  durationMs: null,
  status: 'unimportable',
  cloudOnly: false,
  tagsState: 'read',
}

const fix: Fix = { run: async () => true, readOnly: null, busy: false, rootFolder: '/Music' }

function renderItem(cause: UnimportableCause | null, detail: string | null) {
  const item: Item = {
    kind: 'unimportable',
    subject: 'u',
    dismissed: false,
    detail: { type: 'unimportable', song: 'u', cause, detail },
  }
  return render(
    <RouterProvider initial={{ view: 'crate' }}>
      <ItemRow item={item} songs={new Map([['u', SONG]])} fix={fix} />
    </RouterProvider>,
  )
}

describe('Unimportable items', () => {
  it.each(Object.entries(EXPLANATIONS))('explain %s in plain words, with what to do', (cause, { why, todo }) => {
    const { unmount } = renderItem(cause as UnimportableCause, 'technical message')
    expect(screen.getByText(why)).toBeInTheDocument()
    expect(screen.getByText(todo)).toBeInTheDocument()
    unmount()
  })

  it('keeps the technical message under Details', async () => {
    renderItem('damaged', "failed to parse Mpeg file: failed to parse frame 'COMM'")
    expect(screen.getByText('The file is damaged.')).toBeInTheDocument()
    const message = screen.getByText(/failed to parse Mpeg file/)
    expect(message).not.toBeVisible()
    await userEvent.click(screen.getByText('Details'))
    expect(message).toBeVisible()
    expect(screen.getByRole('button', { name: 'Show in Files' })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Dismiss' })).toBeInTheDocument()
  })

  it('says the next scan will tell why for a file found before reasons were kept', () => {
    renderItem(null, null)
    expect(screen.getByText(UNKNOWN.why)).toBeInTheDocument()
    expect(screen.getByText(UNKNOWN.todo)).toBeInTheDocument()
    expect(screen.queryByText('Details')).not.toBeInTheDocument()
  })

  it('has every cause the core reports', () => {
    expect(Object.keys(EXPLANATIONS).sort()).toEqual(['damaged', 'empty', 'not_audio', 'protected', 'unsupported'])
  })
})
