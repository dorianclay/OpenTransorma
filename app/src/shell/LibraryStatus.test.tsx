import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'
import type { LibraryStatus } from '../api'
import { ActivityIndicator, LibraryNotice, LibraryPrompt, RescanButton } from './LibraryStatus'

const open = (over: Partial<Extract<LibraryStatus, { state: 'open' }>> = {}): LibraryStatus => ({
  state: 'open',
  libraryId: 'lib',
  rootFolder: '/m/Music',
  readOnly: null,
  divergence: null,
  activity: { kind: 'idle' },
  ...over,
})

const leaseHeld = (over = {}): LibraryStatus => ({
  state: 'leaseHeld',
  rootFolder: '/m/Music',
  deviceName: 'Studio iMac',
  heartbeatAt: 0,
  probablyStale: false,
  waiting: false,
  ...over,
})

function prompt(status: LibraryStatus) {
  const onLease = vi.fn()
  const onDivergence = vi.fn()
  render(<LibraryPrompt status={status} onLease={onLease} onDivergence={onDivergence} />)
  return { onLease, onDivergence }
}

describe('LibraryPrompt', () => {
  it('asks nothing when the Library is simply open', () => {
    prompt(open())
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  })

  it('offers Open read-only, Wait and Take over when another device holds the lease', async () => {
    const { onLease } = prompt(leaseHeld())
    const dialog = screen.getByRole('dialog', { name: 'This library is open on another device' })
    expect(dialog).toHaveTextContent('Studio iMac')

    await userEvent.click(screen.getByRole('button', { name: 'Open read-only' }))
    await userEvent.click(screen.getByRole('button', { name: 'Wait' }))
    await userEvent.click(screen.getByRole('button', { name: 'Take over' }))
    expect(onLease.mock.calls).toEqual([['openReadOnly'], ['wait'], ['takeOver']])
  })

  it('shows that it is waiting, and hints when the lease looks stale', () => {
    prompt(leaseHeld({ waiting: true, probablyStale: true }))
    expect(screen.getByRole('button', { name: 'Waiting…' })).toBeDisabled()
    expect(screen.getByText(/may have quit without closing/)).toBeInTheDocument()
  })

  it('asks Keep mine or Keep theirs when the Snapshot diverged', async () => {
    const { onDivergence } = prompt(
      open({
        divergence: {
          expectedGeneration: 3,
          theirs: { path: '/m/Music/.opentransorma/library.db', generation: 4, writtenAt: null },
          conflictedCopies: 0,
        },
      }),
    )
    expect(screen.getByRole('dialog', { name: 'This library was changed on another device' })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Keep theirs' }))
    await userEvent.click(screen.getByRole('button', { name: 'Keep mine' }))
    expect(onDivergence.mock.calls).toEqual([['keepTheirs'], ['keepMine']])
  })
})

describe('LibraryNotice', () => {
  it('asks the user to update the app for a newer Library', () => {
    render(<LibraryNotice status={open({ readOnly: { reason: 'newerSchema', found: 9 } })} />)
    expect(screen.getByRole('status')).toHaveTextContent('newer version of OpenTransorma')
    expect(screen.getByRole('status')).toHaveTextContent('Update the app')
  })

  it('says who took the Library over', () => {
    render(<LibraryNotice status={open({ readOnly: { reason: 'leaseLost', deviceName: 'Laptop' } })} />)
    expect(screen.getByRole('status')).toHaveTextContent('Laptop took over this library')
  })

  it('reports a Library that could not be opened', () => {
    render(<LibraryNotice status={{ state: 'failed', rootFolder: null, message: 'gone' }} />)
    expect(screen.getByRole('alert')).toHaveTextContent("Couldn't open the library: gone")
  })
})

describe('ActivityIndicator', () => {
  it('shows the scan, then a tag-reading progress bar', () => {
    const { rerender } = render(<ActivityIndicator status={open({ activity: { kind: 'scanning' } })} progress={null} />)
    expect(screen.getByRole('status')).toHaveTextContent('Scanning the root folder…')

    const progress = { total: 1200, done: 300, read: 300, unimportable: 0, deferred: 0, failed: 0, cloudOnly: 0 }
    rerender(<ActivityIndicator status={open({ activity: { kind: 'readingTags', progress } })} progress={progress} />)
    const bar = screen.getByRole('progressbar', { name: 'Reading tags' })
    expect(bar).toHaveAttribute('value', '300')
    expect(bar).toHaveAttribute('max', '1200')
    expect(screen.getByRole('status')).toHaveTextContent('Reading tags: 300 of 1,200')
  })

  it('shows nothing when idle', () => {
    const { container } = render(<ActivityIndicator status={open()} progress={null} />)
    expect(container).toBeEmptyDOMElement()
  })
})

describe('RescanButton', () => {
  it('rescans the open Library on click', async () => {
    const onRescan = vi.fn()
    render(<RescanButton status={open()} onRescan={onRescan} />)
    await userEvent.click(screen.getByRole('button', { name: 'Rescan' }))
    expect(onRescan).toHaveBeenCalledOnce()
  })

  it('waits while the Library is scanning or reading Tags', () => {
    render(<RescanButton status={open({ activity: { kind: 'scanning' } })} onRescan={vi.fn()} />)
    expect(screen.getByRole('button', { name: 'Rescan' })).toBeDisabled()
  })

  it('is not offered read-only or with no Library open', () => {
    const { container, rerender } = render(
      <RescanButton status={open({ readOnly: { reason: 'openElsewhere', deviceName: 'iMac' } })} onRescan={vi.fn()} />,
    )
    expect(container).toBeEmptyDOMElement()
    rerender(<RescanButton status={{ state: 'noLibrary' }} onRescan={vi.fn()} />)
    expect(container).toBeEmptyDOMElement()
  })
})
