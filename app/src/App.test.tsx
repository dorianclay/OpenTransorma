import { render, screen } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'
import App from './App'

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(() => Promise.resolve('0.1.0')),
}))

describe('App', () => {
  it('shows the core version reported by the Rust core', async () => {
    render(<App />)
    expect(screen.getByRole('heading', { name: 'OpenTransorma' })).toBeInTheDocument()
    expect(await screen.findByText('core 0.1.0')).toBeInTheDocument()
  })
})
