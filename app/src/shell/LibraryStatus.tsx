// What the open Library needs to tell or ask the user: the open-flow prompts
// (another device holds the lease; the Snapshot diverged), read-only notices,
// and how far scanning and tag reading have got. Deliberately plain for now.
import type { ReactNode } from 'react'
import type { DivergenceAnswer, LeaseChoice, LibraryStatus, TagProgress } from '../api'

function Prompt({ title, children, actions }: { title: string; children: ReactNode; actions: ReactNode }) {
  return (
    <div className="prompt-backdrop">
      <div role="dialog" aria-modal="true" aria-labelledby="prompt-title" className="prompt">
        <h2 id="prompt-title">{title}</h2>
        {children}
        <div className="prompt-actions">{actions}</div>
      </div>
    </div>
  )
}

function when(ms: number): string {
  return new Date(ms).toLocaleString()
}

/** The open-flow prompts, as modal dialogs. Renders nothing when there's nothing to ask. */
export function LibraryPrompt({
  status,
  onLease,
  onDivergence,
}: {
  status: LibraryStatus
  onLease: (choice: LeaseChoice) => void
  onDivergence: (answer: DivergenceAnswer) => void
}) {
  if (status.state === 'leaseHeld') {
    return (
      <Prompt
        title="This library is open on another device"
        actions={
          <>
            <button type="button" className="button" onClick={() => onLease('cancel')}>
              Cancel
            </button>
            <button type="button" className="button" onClick={() => onLease('openReadOnly')}>
              Open read-only
            </button>
            <button type="button" className="button" disabled={status.waiting} onClick={() => onLease('wait')}>
              {status.waiting ? 'Waiting…' : 'Wait'}
            </button>
            <button type="button" className="button" onClick={() => onLease('takeOver')}>
              Take over
            </button>
          </>
        }
      >
        <p>
          <strong>{status.deviceName}</strong> has it open for changes (last heard from {when(status.heartbeatAt)}).
        </p>
        {status.probablyStale && (
          <p>It hasn't been heard from for a while, so it may have quit without closing the library.</p>
        )}
        <p className="muted small">
          {status.waiting
            ? 'Waiting for it to close the library. It opens here as soon as it does.'
            : 'Taking over while the other device still has changes can lose them.'}
        </p>
      </Prompt>
    )
  }
  if (status.state === 'open' && status.divergence && !status.readOnly) {
    const theirs = status.divergence.theirs
    return (
      <Prompt
        title="This library was changed on another device"
        actions={
          <>
            <button type="button" className="button" onClick={() => onDivergence('keepMine')}>
              Keep mine
            </button>
            <button type="button" className="button" disabled={!theirs} onClick={() => onDivergence('keepTheirs')}>
              Keep theirs
            </button>
          </>
        }
      >
        <p>
          The library in the root folder isn't the one this device last saved
          {theirs?.writtenAt ? ` (theirs was saved ${when(theirs.writtenAt)})` : ''}. Choose which changes to keep;
          the other device's are discarded. Plays from both are always kept.
        </p>
      </Prompt>
    )
  }
  return null
}

/** Why the Library is read-only, or why it couldn't be opened. */
export function LibraryNotice({ status }: { status: LibraryStatus }) {
  if (status.state === 'failed') {
    return (
      <p role="alert" className="error">
        Couldn't open the library: {status.message}
      </p>
    )
  }
  if (status.state !== 'open' || !status.readOnly) return null
  const ro = status.readOnly
  const text =
    ro.reason === 'newerSchema'
      ? 'This library was saved by a newer version of OpenTransorma, so it is open read-only. Update the app to make changes.'
      : ro.reason === 'openElsewhere'
        ? `Open read-only: ${ro.deviceName} has this library open for changes.`
        : `${ro.deviceName} took over this library, so it is now read-only here.`
  return (
    <p role="status" className="notice">
      {text}
    </p>
  )
}

/**
 * The manual **Rescan**: walks the whole Root Folder again. Changes made while the app is
 * open are picked up by the file watcher; this is for anything it missed. Only offered
 * while the Library is open for changes and not already busy.
 */
export function RescanButton({ status, onRescan }: { status: LibraryStatus; onRescan: () => void }) {
  if (status.state !== 'open' || status.readOnly) return null
  const busy = status.activity.kind !== 'idle'
  return (
    <button
      type="button"
      className="button"
      disabled={busy}
      title="Look at every file in the root folder again"
      onClick={onRescan}
    >
      Rescan
    </button>
  )
}

/** Scanning and tag reading, with a progress bar. */
export function ActivityIndicator({ status, progress }: { status: LibraryStatus; progress: TagProgress | null }) {
  if (status.state === 'opening') {
    return (
      <div role="status" className="tag-progress muted">
        Opening the library…
      </div>
    )
  }
  if (status.state !== 'open') return null
  if (status.activity.kind === 'scanning') {
    return (
      <div role="status" className="tag-progress muted">
        Scanning the root folder…
      </div>
    )
  }
  if (!progress || progress.total === 0) return null
  return (
    <div role="status" className="tag-progress">
      <progress max={progress.total} value={progress.done} aria-label="Reading tags" />
      <span className="muted">
        Reading tags: {progress.done.toLocaleString()} of {progress.total.toLocaleString()}
      </span>
    </div>
  )
}
