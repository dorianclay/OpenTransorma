import { act, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { SongMenu } from '../menus/SongMenu'
import { RouterProvider } from '../router'
import { useRouter } from '../routes'
import { SettingsPage } from '../settings/SettingsPage'
import type { LookupSettings, LookupStatus } from './api'
import { WHAT_IS_SENT } from './lookUp'

const { invoke, listeners } = vi.hoisted(() => ({
  invoke: vi.fn(),
  listeners: new Map<string, Set<() => void>>(),
}))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, handler: () => void) => {
    if (!listeners.has(name)) listeners.set(name, new Set())
    listeners.get(name)!.add(handler)
    return () => listeners.get(name)!.delete(handler)
  },
}))

let settings: LookupSettings
let status: LookupStatus

beforeEach(() => {
  invoke.mockReset()
  listeners.clear()
  settings = { enabled: false, hasDiscogsToken: false }
  status = { activity: 'off', queued: 0, discogsRefused: false, progress: { checked: 0, due: 12 } }
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    switch (cmd) {
      case 'lookup_settings':
        return settings
      case 'lookup_status':
        return status
      case 'lookup_set_enabled':
        settings = { ...settings, enabled: args!.on as boolean }
        status = { ...status, activity: settings.enabled ? 'working' : 'off' }
        return settings
      case 'lookup_set_discogs_token':
        settings = { ...settings, hasDiscogsToken: args!.token !== null }
        return settings
      case 'lookup_songs':
        return { queued: settings.enabled ? (args!.songs as string[]).length : 0, enabled: settings.enabled }
      case 'playlist_tree':
        return { folders: [], playlists: [] }
      case 'app_icon_settings':
        return { settings: { crateColour: 'blue', tile: null }, crates: [], tiles: [], platform: 'macos' }
      case 'app_icon_preview':
        return 'data:image/png;base64,'
      default:
        throw new Error(`unexpected command ${cmd}`)
    }
  })
})

/** Shows which page the router is on. */
function Where() {
  const { route } = useRouter()
  return <p data-testid="where">{route.view}</p>
}

describe('Settings: online lookup', () => {
  it('is off by default and says what is sent and to whom', async () => {
    render(<SettingsPage />)
    const toggle = await screen.findByRole('switch', { name: /look up missing tags and covers online/i })
    await waitFor(() => expect(toggle).not.toBeDisabled())
    expect(toggle).not.toBeChecked()
    expect(screen.getByText(WHAT_IS_SENT)).toBeInTheDocument()
    expect(WHAT_IS_SENT).toMatch(/artist, album and title/)
    expect(WHAT_IS_SENT).toMatch(/MusicBrainz/)
    expect(WHAT_IS_SENT).toMatch(/Discogs/)
    expect(WHAT_IS_SENT).toMatch(/No audio, file names/)
  })

  it('turns lookup on and shows what it is doing', async () => {
    const user = userEvent.setup()
    render(<SettingsPage />)
    const toggle = await screen.findByRole('switch')
    await waitFor(() => expect(toggle).not.toBeDisabled())
    await user.click(toggle)
    expect(invoke).toHaveBeenCalledWith('lookup_set_enabled', { on: true })
    expect(await screen.findByRole('status')).toHaveTextContent('Looking up… 12 songs still to check.')
    status = { ...status, activity: 'waiting' }
    act(() => listeners.get('lookup-status')?.forEach((h) => h()))
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent(/Offline or a service is busy/))
  })

  it('saves a Discogs token without ever showing it back', async () => {
    const user = userEvent.setup()
    render(<SettingsPage />)
    const input = await screen.findByLabelText('Discogs personal access token')
    await waitFor(() => expect(input).not.toBeDisabled())
    expect(input).toHaveAttribute('type', 'password')
    await user.type(input, '  my-token  ')
    await user.click(screen.getByRole('button', { name: 'Save token' }))
    expect(invoke).toHaveBeenCalledWith('lookup_set_discogs_token', { token: 'my-token' })
    expect(await screen.findByText('A token is saved.')).toBeInTheDocument()
    expect(screen.queryByDisplayValue(/my-token/)).toBeNull()

    await user.click(screen.getByRole('button', { name: 'Remove token' }))
    expect(invoke).toHaveBeenCalledWith('lookup_set_discogs_token', { token: null })
    expect(await screen.findByLabelText('Discogs personal access token')).toBeInTheDocument()
  })
})

describe('Look up online…', () => {
  function renderMenu() {
    const onClose = vi.fn()
    render(
      <RouterProvider>
        <Where />
        <SongMenu songs={['a', 'b']} at={{ x: 0, y: 0 }} onClose={onClose} />
      </RouterProvider>,
    )
    return onClose
  }

  it('queues the selected Songs first', async () => {
    settings = { enabled: true, hasDiscogsToken: false }
    const user = userEvent.setup()
    const onClose = renderMenu()
    await user.click(screen.getByRole('menuitem', { name: 'Look up online…' }))
    expect(onClose).toHaveBeenCalled()
    expect(invoke).toHaveBeenCalledWith('lookup_songs', { songs: ['a', 'b'] })
    await waitFor(() => expect(invoke.mock.calls.filter(([cmd]) => cmd !== 'library_status')).toHaveLength(1))
    expect(screen.getByTestId('where')).toHaveTextContent('home')
  })

  it('opens Settings while lookup is off', async () => {
    const user = userEvent.setup()
    renderMenu()
    await user.click(screen.getByRole('menuitem', { name: 'Look up online…' }))
    await waitFor(() => expect(screen.getByTestId('where')).toHaveTextContent('settings'))
  })
})
