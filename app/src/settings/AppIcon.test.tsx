// Settings → Appearance → App icon (#155).
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { AppIconSettings, AppIconView } from './appIcon'
import { AppearanceSection } from './AppearanceSettings'

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))
vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({ setTheme: async () => {} }),
}))

let saved: AppIconSettings
let platform: string
let failSave: boolean

const view = (): AppIconView => ({
  settings: saved,
  crates: [
    { name: 'blue', colour: '#2f5fe0' },
    { name: 'red', colour: '#e0362b' },
    { name: 'yellow', colour: '#f5b800' },
    { name: 'black', colour: '#454b59' },
    { name: 'green', colour: '#2fb54a' },
  ],
  tiles: [
    { name: 'orange', colour: '#ffb35c', bottom: '#f26a3a' },
    { name: 'white', colour: '#ffffff', bottom: '#e8e4dc' },
    { name: 'charcoal', colour: '#52525c', bottom: '#26262c' },
    { name: 'skyBlue', colour: '#a8dcff', bottom: '#4fa6ee' },
    { name: 'pink', colour: '#ffc2d6', bottom: '#f0709c' },
  ],
  platform,
})

const saves = () => invoke.mock.calls.filter(([cmd]) => cmd === 'set_app_icon').map(([, args]) => args.settings)

beforeEach(() => {
  invoke.mockReset()
  saved = { crateColour: 'blue', tile: null }
  platform = 'macos'
  failSave = false
  invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    switch (cmd) {
      case 'app_icon_settings':
        return view()
      case 'set_app_icon':
        if (failSave) throw 'device.json is read-only'
        saved = args!.settings as AppIconSettings
        return null
      case 'app_icon_preview': {
        const s = args!.settings as AppIconSettings
        return `data:${s.crateColour},${s.tile},${args!.size}`
      }
      case 'waveform_settings':
        return null
      default:
        throw new Error(`unexpected command ${cmd}`)
    }
  })
})

const crateGroup = () => screen.getByRole('radiogroup', { name: 'Crate colour' })

describe('App icon settings', () => {
  it('shows the default: a blue crate, no tile, and a preview at two sizes', async () => {
    render(<AppearanceSection />)
    const blue = await within(await waitFor(crateGroup)).findByRole('radio', { name: 'Blue' })
    expect(blue).toBeChecked()
    for (const name of ['Red', 'Yellow', 'Black', 'Green', 'Custom…'])
      expect(within(crateGroup()).getByRole('radio', { name })).not.toBeChecked()
    expect(screen.getByRole('switch', { name: 'Tile behind the icon' })).not.toBeChecked()
    expect(screen.queryByRole('radiogroup', { name: 'Tile colour' })).not.toBeInTheDocument()
    await waitFor(() => expect(screen.getByAltText('The app icon, large')).toHaveAttribute('src', 'data:blue,null,256'))
    expect(screen.getByAltText('The app icon, small')).toHaveAttribute('src', 'data:blue,null,64')
    expect(screen.getByText(/Finder and the Dock before launch show the default icon\./)).toBeInTheDocument()
    expect(saves()).toEqual([])
  })

  it('names Explorer on Windows', async () => {
    platform = 'windows'
    render(<AppearanceSection />)
    expect(await screen.findByText(/Explorer and the Start menu show the default icon\./)).toBeInTheDocument()
    expect(screen.queryByText(/Finder/)).not.toBeInTheDocument()
  })

  it('saves and applies a preset crate colour at once, and previews it', async () => {
    render(<AppearanceSection />)
    await userEvent.click(await within(await waitFor(crateGroup)).findByRole('radio', { name: 'Red' }))
    expect(saves()).toEqual([{ crateColour: 'red', tile: null }])
    await waitFor(() => expect(screen.getByAltText('The app icon, large')).toHaveAttribute('src', 'data:red,null,256'))
  })

  it('turns the tile on in orange, then takes another tile colour', async () => {
    render(<AppearanceSection />)
    await userEvent.click(await screen.findByRole('switch', { name: 'Tile behind the icon' }))
    expect(saves()).toEqual([{ crateColour: 'blue', tile: 'orange' }])
    const tiles = screen.getByRole('radiogroup', { name: 'Tile colour' })
    expect(within(tiles).getByRole('radio', { name: 'Orange' })).toBeChecked()
    for (const name of ['White', 'Charcoal', 'Sky blue', 'Pink', 'Custom…'])
      expect(within(tiles).getByRole('radio', { name })).toBeInTheDocument()
    await userEvent.click(within(tiles).getByRole('radio', { name: 'Sky blue' }))
    expect(saves().at(-1)).toEqual({ crateColour: 'blue', tile: 'skyBlue' })
    await waitFor(() =>
      expect(screen.getByAltText('The app icon, small')).toHaveAttribute('src', 'data:blue,skyBlue,64'),
    )
    // Off, and on again: the tile colour comes back.
    await userEvent.click(screen.getByRole('switch', { name: 'Tile behind the icon' }))
    expect(saves().at(-1)).toEqual({ crateColour: 'blue', tile: null })
    await userEvent.click(screen.getByRole('switch', { name: 'Tile behind the icon' }))
    expect(saves().at(-1)).toEqual({ crateColour: 'blue', tile: 'skyBlue' })
  })

  it('takes a custom crate colour, saved once the colour settles', async () => {
    render(<AppearanceSection />)
    await userEvent.click(await within(await waitFor(crateGroup)).findByRole('radio', { name: 'Custom…' }))
    // Custom… starts from the crate's current colour.
    expect(saves()).toEqual([{ crateColour: '#2f5fe0', tile: null }])
    const input = screen.getByLabelText('Custom crate colour')
    expect(input).toHaveValue('#2f5fe0')
    fireEvent.change(input, { target: { value: '#123456' } })
    fireEvent.change(input, { target: { value: '#AB3456' } })
    await waitFor(() => expect(saves()).toEqual([{ crateColour: '#2f5fe0', tile: null }, { crateColour: '#ab3456', tile: null }]))
    await waitFor(() =>
      expect(screen.getByAltText('The app icon, large')).toHaveAttribute('src', 'data:#ab3456,null,256'),
    )
  })

  it('shows a saved custom tile', async () => {
    saved = { crateColour: 'green', tile: '#00ff88' }
    render(<AppearanceSection />)
    const tiles = await screen.findByRole('radiogroup', { name: 'Tile colour' })
    expect(within(tiles).getByRole('radio', { name: 'Custom…' })).toBeChecked()
    expect(screen.getByLabelText('Custom tile colour')).toHaveValue('#00ff88')
    expect(within(crateGroup()).getByRole('radio', { name: 'Green' })).toBeChecked()
  })

  it('says when the icon could not be saved', async () => {
    failSave = true
    render(<AppearanceSection />)
    await userEvent.click(await within(await waitFor(crateGroup)).findByRole('radio', { name: 'Yellow' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('device.json is read-only')
  })
})
