// Settings → Diagnostics: the log folder and Show log file (#168).
import { render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { DiagnosticsSection } from './DiagnosticsSettings'

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn() }))
vi.mock('@tauri-apps/api/core', () => ({ invoke }))

const FOLDER = '/Users/someone/Library/Logs/io.github.dorianclay.opentransorma'
let revealFails: boolean

beforeEach(() => {
  invoke.mockReset()
  revealFails = false
  invoke.mockImplementation(async (cmd: string) => {
    switch (cmd) {
      case 'log_folder':
        return FOLDER
      case 'reveal_log_folder':
        if (revealFails) throw "couldn't open the log folder: not found"
        return null
      default:
        throw new Error(`unexpected command ${cmd}`)
    }
  })
})

const normalize = (s: string | null) => (s ?? '').replace(/\r\n/g, '\n')

describe('Diagnostics', () => {
  it('shows the log folder and what the log holds', async () => {
    render(<DiagnosticsSection />)
    const section = screen.getByRole('region', { name: 'Diagnostics' })
    expect(within(section).getByRole('heading', { name: 'Log file' })).toBeInTheDocument()
    await waitFor(() => expect(within(section).getByLabelText('Log folder')).toHaveTextContent(FOLDER))
    expect(normalize(section.textContent)).toMatch(/no music files and no list of your library/)
  })

  it('reveals the log file', async () => {
    render(<DiagnosticsSection />)
    const button = screen.getByRole('button', { name: 'Show log file' })
    await waitFor(() => expect(button).toBeEnabled())
    await userEvent.click(button)
    expect(invoke).toHaveBeenCalledWith('reveal_log_folder')
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })

  it('says when the folder could not be opened', async () => {
    revealFails = true
    render(<DiagnosticsSection />)
    const button = screen.getByRole('button', { name: 'Show log file' })
    await waitFor(() => expect(button).toBeEnabled())
    await userEvent.click(button)
    expect(await screen.findByRole('alert')).toHaveTextContent("couldn't open the log folder: not found")
  })

  it('keeps Show log file off until the folder is known', () => {
    invoke.mockImplementation(() => new Promise(() => {}))
    render(<DiagnosticsSection />)
    expect(screen.getByRole('button', { name: 'Show log file' })).toBeDisabled()
  })
})
