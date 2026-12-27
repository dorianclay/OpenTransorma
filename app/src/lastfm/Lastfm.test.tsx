// Last.fm in Settings, its toast and the badge on the Settings button
// (docs/spec/lastfm.md), against a pretend app/src-tauri/src/lastfm.rs.
import { readFileSync } from 'node:fs'
import { act, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { PlaylistOverlays } from '../playlists/Overlays'
import { closeDialog } from '../playlists/store'
import { RouterProvider } from '../router'
import { routePath, useRouter } from '../routes'
import { NOTICE_MS } from '../shell/NoticeToast'
import { TopBar } from '../shell/Shell'
import type { LastfmProblem, LastfmView } from './api'
import { LastfmSettingsSection } from './LastfmSettings'
import { LastfmToast } from './LastfmToast'
import { WHAT_IS_SENT, ago, statusText } from './text'

const { invoke, listeners } = vi.hoisted(() => ({
  invoke: vi.fn(),
  listeners: new Map<string, Set<(e: { payload: unknown }) => void>>(),
}))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, handler: (e: { payload: unknown }) => void) => {
    if (!listeners.has(name)) listeners.set(name, new Set())
    listeners.get(name)!.add(handler)
    return () => listeners.get(name)!.delete(handler)
  },
}))

const NOTHING: LastfmView = {
  hasKey: false,
  account: null,
  sendPlays: false,
  showNowPlaying: false,
  lastSentAt: null,
  waiting: 0,
  problem: null,
  retrying: false,
  connecting: null,
  connectError: null,
}
const CONNECTED: LastfmView = { ...NOTHING, hasKey: true, account: 'tester', sendPlays: true }

let view: LastfmView
/** What connecting leads to. */
let connecting: Partial<LastfmView>

/** The status changes by itself, as the worker announces it. */
function announce(change: Partial<LastfmView>) {
  view = { ...view, ...change }
  act(() => listeners.get('lastfm-status')?.forEach((h) => h({ payload: view })))
}

beforeEach(() => {
  invoke.mockReset()
  listeners.clear()
  view = NOTHING
  connecting = { hasKey: true, connecting: { stage: 'allowing' } }
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    switch (cmd) {
      case 'lastfm_status':
        return view
      case 'lastfm_open_key_page':
        return null
      case 'lastfm_connect':
        view = { ...view, connectError: null, ...connecting }
        return null
      case 'lastfm_cancel':
        view = { ...view, connecting: null, connectError: null }
        return null
      case 'lastfm_confirm_account':
        view = { ...CONNECTED, account: 'someone-else' }
        return null
      case 'lastfm_set_send_plays':
        view = { ...view, sendPlays: args!.on as boolean }
        return null
      case 'lastfm_set_show_now_playing':
        view = { ...view, showNowPlaying: args!.on as boolean }
        return null
      case 'lastfm_disconnect':
        view = { ...NOTHING, hasKey: true }
        return null
      case 'lastfm_remove_key':
        view = NOTHING
        return null
      default:
        throw new Error(`unexpected command ${cmd}`)
    }
  })
})

afterEach(() => {
  vi.useRealTimers()
  act(() => closeDialog())
})

const called = (cmd: string) => invoke.mock.calls.filter(([c]) => c === cmd)
const button = (name: string | RegExp) => screen.findByRole('button', { name })

function renderSettings() {
  render(
    <>
      <LastfmSettingsSection />
      <PlaylistOverlays />
    </>,
  )
}

async function answerDialog(name: string, says: RegExp, choose: string) {
  const dialog = await screen.findByRole('dialog', { name })
  expect(dialog).toHaveTextContent(says)
  await userEvent.click(within(dialog).getByRole('button', { name: choose }))
}

describe('Settings: connecting Last.fm', () => {
  it('explains the key, and says what is sent in the words of the spec', async () => {
    renderSettings()
    await userEvent.click(await button('Create an API key on Last.fm'))
    expect(called('lastfm_open_key_page')).toHaveLength(1)
    const section = screen.getByRole('region', { name: 'Last.fm' })
    expect(section).toHaveTextContent(/needs a paid Last.fm Pro account/)
    expect(section).toHaveTextContent(/shared secret only once, so save it/)
    expect(section).toHaveTextContent(WHAT_IS_SENT)
    const spec = readFileSync('../docs/spec/lastfm.md', 'utf8')
    expect(spec).toContain(`**Settings says what is sent:** "${WHAT_IS_SENT}"`)
  })

  it('connects with a pasted key and secret, and notices access by itself', async () => {
    renderSettings()
    const connect = await button('Connect')
    expect(connect).toBeDisabled()
    const secret = screen.getByLabelText('Last.fm shared secret')
    expect(secret).toHaveAttribute('type', 'password')
    expect(screen.getByLabelText('Last.fm API key')).toHaveAttribute('type', 'password')
    await userEvent.type(screen.getByLabelText('Last.fm API key'), 'fake-key')
    await userEvent.type(secret, 'fake-secret')
    await userEvent.click(connect)
    expect(called('lastfm_connect')).toEqual([['lastfm_connect', { key: 'fake-key', secret: 'fake-secret' }]])
    expect(await screen.findByText(/Allow access on the Last.fm page/)).toBeInTheDocument()

    announce({ ...CONNECTED, connecting: null })
    expect(screen.getByText('Connected as tester. No plays sent yet.')).toBeInTheDocument()
    expect(screen.getByRole('switch', { name: 'Send plays' })).toBeChecked()
    expect(screen.queryByLabelText('Last.fm API key')).not.toBeInTheDocument()
  })

  it('stops waiting on cancel, and then needs one click', async () => {
    view = { ...NOTHING, hasKey: true, connecting: { stage: 'allowing' } }
    renderSettings()
    await userEvent.click(await button('Cancel'))
    expect(called('lastfm_cancel')).toHaveLength(1)
    await userEvent.click(await button('Connect'))
    expect(called('lastfm_connect')).toEqual([['lastfm_connect', { key: null, secret: null }]])
  })

  it('says a wrong secret, and keeps what was typed to correct it', async () => {
    connecting = { connectError: 'Last.fm refused the shared secret.' }
    renderSettings()
    await userEvent.type(await screen.findByLabelText('Last.fm API key'), 'fake-key')
    await userEvent.type(screen.getByLabelText('Last.fm shared secret'), 'wrong')
    await userEvent.click(await button('Connect'))
    expect(await screen.findByRole('alert')).toHaveTextContent('refused the shared secret')
    expect(screen.getByLabelText('Last.fm API key')).toHaveValue('fake-key')
  })

  it('asks before another account drops the waiting plays', async () => {
    view = {
      ...CONNECTED,
      problem: 'signIn',
      waiting: 3,
      connecting: { stage: 'otherAccount', account: 'someone-else', waiting: 3 },
    }
    renderSettings()
    expect(
      await screen.findByText(/3 plays still wait to be sent to tester\. Connecting someone-else drops them\./),
    ).toBeInTheDocument()
    await userEvent.click(await button('Connect someone-else'))
    expect(await screen.findByText(/^Connected as someone-else\./)).toBeInTheDocument()
  })
})

describe('Settings: once connected', () => {
  it('shows a short status', () => {
    const now = 1_800_000_000_000
    const sent = { ...CONNECTED, lastSentAt: now - 5 * 60_000 - 1, waiting: 3 }
    expect(statusText(sent, now)).toBe('Connected as tester. Last play sent 5 minutes ago. 3 waiting.')
    expect(statusText({ ...sent, retrying: true }, now)).toMatch(/can't be reached right now: trying again later\.$/)
    expect(ago(now + 1000, now)).toBe('just now')
    expect(ago(now - 60_000, now)).toBe('1 minute ago')
    expect(ago(now - 90 * 60_000, now)).toBe('1 hour ago')
    expect(ago(now - 49 * 3_600_000, now)).toBe('2 days ago')
  })

  it('switches sending off, saying it is never made up for', async () => {
    view = CONNECTED
    renderSettings()
    await userEvent.click(await screen.findByRole('switch', { name: 'Send plays' }))
    expect(called('lastfm_set_send_plays')).toEqual([['lastfm_set_send_plays', { on: false }]])
    await waitFor(() => expect(screen.getByRole('switch', { name: 'Send plays' })).not.toBeChecked())
    expect(screen.getByText(/never sent, even if you turn it on later/)).toBeInTheDocument()
  })

  it("shows what's playing now only once that is turned on", async () => {
    view = CONNECTED
    renderSettings()
    const playing = await screen.findByRole('switch', { name: "Show what's playing now" })
    expect(playing).not.toBeChecked()
    await userEvent.click(playing)
    expect(called('lastfm_set_show_now_playing')).toEqual([['lastfm_set_show_now_playing', { on: true }]])
    await waitFor(() => expect(playing).toBeChecked())
  })

  it('says how many waiting plays disconnecting drops, counted just then', async () => {
    view = CONNECTED
    renderSettings()
    await button('Disconnect')
    view = { ...CONNECTED, waiting: 2 }
    await userEvent.click(await button('Disconnect'))
    await answerDialog('Disconnect Last.fm?', /2 plays still waiting to be sent will be dropped/, 'Cancel')
    expect(called('lastfm_disconnect')).toHaveLength(0)
    await userEvent.click(await button('Disconnect'))
    await answerDialog('Disconnect Last.fm?', /API key and secret are kept/, 'Disconnect')
    expect(called('lastfm_disconnect')).toHaveLength(1)
    expect(await screen.findByText('Your API key and secret are saved.')).toBeInTheDocument()
  })

  it('warns before removing the key that Last.fm will not show the secret again', async () => {
    view = { ...CONNECTED, waiting: 1 }
    renderSettings()
    await userEvent.click(await button('Remove key'))
    await answerDialog(
      'Remove the API key?',
      /won't show the secret again.*also disconnects.*1 play still waiting to be sent will be dropped/,
      'Remove key',
    )
    expect(called('lastfm_remove_key')).toHaveLength(1)
    expect(await screen.findByLabelText('Last.fm API key')).toHaveValue('')
  })

  it.each<[LastfmProblem, RegExp, boolean]>([
    ['signIn', /no longer accepts this sign-in.*Connect again/, false],
    ['apiKey', /refused the API key.*Enter the key/, true],
    ['secret', /refused the shared secret.*Enter the key/, true],
    ['suspended', /suspended this API key.*Write to Last\.fm/, true],
  ])('says what is wrong and how to fix it: %s', async (problem, says, asksForKey) => {
    view = { ...CONNECTED, problem, waiting: 1 }
    renderSettings()
    await screen.findByText(/^Last\.fm account: tester/)
    expect(screen.getByRole('region', { name: 'Last.fm' })).toHaveTextContent(says)
    expect(screen.queryByLabelText('Last.fm API key') !== null).toBe(asksForKey)
    expect(screen.getByRole('button', { name: asksForKey ? 'Connect' : 'Connect again' })).toBeInTheDocument()
  })
})

describe('When Last.fm needs the user', () => {
  function Where() {
    return <output aria-label="route">{routePath(useRouter().route)}</output>
  }
  async function renderShell() {
    const toggle = { open: true, toggle: () => {} }
    render(
      <RouterProvider>
        <TopBar left={toggle} right={toggle} />
        <LastfmToast />
        <Where />
      </RouterProvider>,
    )
    await vi.waitFor(() => expect(called('lastfm_status')).not.toHaveLength(0))
    await act(async () => {})
  }
  const toast = () => screen.queryByRole('group', { name: 'Last.fm notice' })
  const badged = () => screen.queryByRole('button', { name: 'Settings, Last.fm needs attention' })

  it('a toast says so once and a badge stays, until it is fixed', async () => {
    view = CONNECTED
    await renderShell()
    expect(toast()).toBeNull()
    expect(badged()).toBeNull()

    announce({ problem: 'signIn' })
    expect(toast()).toHaveTextContent('Last.fm no longer accepts this sign-in.')
    expect(badged()).toBeInTheDocument()
    await userEvent.click(within(toast()!).getByRole('button', { name: 'Open settings' }))
    expect(screen.getByRole('status', { name: 'route' })).toHaveTextContent('/settings')
    expect(toast()).toBeNull()
    // Still the same trouble, whatever else changes: no second toast.
    announce({ waiting: 4 })
    announce({ problem: 'apiKey' })
    expect(toast()).toBeNull()
    expect(badged()).toBeInTheDocument()

    announce({ problem: null })
    expect(badged()).toBeNull()
    expect(screen.getByRole('button', { name: 'Settings' })).toBeInTheDocument()
    announce({ problem: 'signIn' })
    expect(toast()).toBeInTheDocument()
    announce({ problem: null })
    expect(toast()).toBeNull()
  })

  it('says it again when the app starts, and the toast goes by itself', async () => {
    vi.useFakeTimers()
    view = { ...CONNECTED, problem: 'suspended' }
    await renderShell()
    expect(toast()).toHaveTextContent('suspended')
    act(() => vi.advanceTimersByTime(NOTICE_MS))
    expect(toast()).toBeNull()
    expect(badged()).toBeInTheDocument()
  })

  it('being offline shows neither', async () => {
    view = CONNECTED
    await renderShell()
    announce({ retrying: true, waiting: 2 })
    expect(toast()).toBeNull()
    expect(badged()).toBeNull()
  })
})
