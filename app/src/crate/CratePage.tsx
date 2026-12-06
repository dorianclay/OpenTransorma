// The Housekeeping Crate (docs/spec/housekeeping-crate.md): everything in the Library
// that needs a look, in collapsible sections, most urgent first, each kind of item with
// its fixes. A filter shows the Dismissed items instead, to review or undo. A read-only
// Library shows the Crate with its fixes off.
import { Fragment, createElement, useEffect, useId, useState } from 'react'
import type { ReactNode } from 'react'
import * as app from '../api'
import type { LibraryStatus } from '../api'
import { usePersistentState } from '../persist'
import { useScrollRestore } from '../scroll'
import { openDialog, showToast } from '../playlists/store'
import { filesAndSize, formatSize } from '../tags/api'
import * as api from './api'
import type { SectionCount, Show } from './api'
import { ChecklistDialog } from './Dialogs'
import { cancelDownload, clearDownloadSummary, downloadAndRead, summary, useDownload } from './download'
import { CRATE_GROUPS } from './groups'
import type { CrateGroup } from './groups'
import { KindGroup } from './KindGroup'
import { OPEN_AT_FIRST, SECTION_TITLE, plural, readOnlyReason } from './kinds'
import { useCrate } from './store'
import './crate.css'
import { Icon } from '../shell/Icon'

const isBoolean = (v: unknown): v is boolean => typeof v === 'boolean'

function useLibraryStatus(): LibraryStatus {
  const [status, setStatus] = useState<LibraryStatus>({ state: 'starting' })
  useEffect(() => {
    const stop = app.on('library-status', setStatus)
    Promise.resolve()
      .then(app.libraryStatus)
      .then((s) => s && setStatus(s), () => {})
    return stop
  }, [])
  return status
}

export function CratePage() {
  const { overview, generation } = useCrate()
  const status = useLibraryStatus()
  const readOnly = readOnlyReason(status)
  const rootFolder = status.state === 'open' ? status.rootFolder : null
  const [show, setShow] = useState<Show>('active')
  // Its sections' items arrive later; restoring waits for them to make room.
  useScrollRestore('page', overview !== null || status.state === 'noLibrary')

  const needing = overview ? overview.sections.reduce((n, s) => n + s.active, 0) : 0
  return (
    <section className="page-body crate">
      <h1 className="page-title">Housekeeping crate</h1>
      {status.state === 'noLibrary' ? (
        <p className="empty muted">Everything in your library that needs attention will gather here.</p>
      ) : !overview ? (
        <p className="empty muted">Looking for what needs attention…</p>
      ) : (
        <>
          <div className="crate-top">
            <p className="muted">
              {needing === 0
                ? 'Nothing needs attention.'
                : `${plural(overview.badge, 'item')} need${overview.badge === 1 ? 's' : ''} a decision or a fix · ${plural(needing, 'item')} in all`}
            </p>
            <div className="crate-filter" role="group" aria-label="Show">
              <button
                type="button"
                className="pill"
                aria-pressed={show === 'active'}
                onClick={() => setShow('active')}
              >
                Needs attention
              </button>
              <button
                type="button"
                className="pill"
                aria-pressed={show === 'dismissed'}
                onClick={() => setShow('dismissed')}
              >
                Dismissed ({overview.dismissed.toLocaleString()})
              </button>
            </div>
          </div>
          {readOnly && (
            <p role="status" className="notice crate-readonly">
              {readOnly}
            </p>
          )}
          {overview.sections.map((section) => (
            <Fragment key={section.section}>
              <SectionBlock
                section={section}
                show={show}
                generation={generation}
                readOnly={readOnly}
                rootFolder={rootFolder}
                notReadYetBytes={overview.notReadYetBytes}
              />
              {show === 'active' &&
                CRATE_GROUPS.filter((g) => g.after === section.section).map((g) => (
                  <ExtraGroup key={g.id} group={g} readOnly={readOnly} />
                ))}
            </Fragment>
          ))}
        </>
      )}
    </section>
  )
}

/** A collapsible part of the page; remembers whether it is open. */
function Collapsible({
  id,
  title,
  count,
  openAtFirst,
  extra,
  children,
}: {
  id: string
  title: string
  count: number | null
  openAtFirst: boolean
  extra?: ReactNode
  children: ReactNode
}) {
  const [open, setOpen] = usePersistentState(`opentransorma.crate.open.${id}`, openAtFirst, isBoolean)
  const bodyId = useId()
  return (
    <section className="crate-section" aria-label={title}>
      <div className="crate-section-head">
        <h2>
          <button type="button" aria-expanded={open} aria-controls={bodyId} onClick={() => setOpen(!open)}>
            <span className="crate-chevron" aria-hidden="true">
              <Icon name={open ? 'collapse' : 'expand'} size={12} />
            </span>
            {title}
            {count !== null && <span className="crate-count">{count.toLocaleString()}</span>}
          </button>
        </h2>
        {extra}
      </div>
      <div id={bodyId} hidden={!open}>
        {open && children}
      </div>
    </section>
  )
}

function SectionBlock({
  section,
  show,
  generation,
  readOnly,
  rootFolder,
  notReadYetBytes,
}: {
  section: SectionCount
  show: Show
  generation: number
  readOnly: string | null
  rootFolder: string | null
  notReadYetBytes: number
}) {
  const count = show === 'active' ? section.active : section.dismissed
  const kinds = section.kinds.filter((k) => (show === 'active' ? k.active : k.dismissed) > 0)
  return (
    <Collapsible
      id={section.section}
      title={SECTION_TITLE[section.section]}
      count={count}
      openAtFirst={OPEN_AT_FIRST[section.section]}
      extra={section.section === 'tag_gaps' && <ChecklistButton readOnly={readOnly} />}
    >
      {section.section === 'not_read_yet' && show === 'active' && (
        <NotReadYet files={count} bytes={notReadYetBytes} readOnly={readOnly} />
      )}
      {kinds.length === 0 && (
        <p className="small muted crate-nothing">{show === 'active' ? 'Nothing here.' : 'Nothing dismissed here.'}</p>
      )}
      {kinds.map((k) => (
        <KindGroup
          key={`${k.kind}-${show}`}
          kind={k.kind}
          show={show}
          count={show === 'active' ? k.active : k.dismissed}
          generation={generation}
          readOnly={readOnly}
          rootFolder={rootFolder}
        />
      ))}
    </Collapsible>
  )
}

/**
 * The count and size, **Download & read all…** (it asks first with the size), and while
 * a run is under way its progress line with Cancel; afterwards what it read.
 */
function NotReadYet({ files, bytes, readOnly }: { files: number; bytes: number; readOnly: string | null }) {
  const { running, cancelling, progress: p, error } = useDownload()
  if (running && p) {
    return (
      <div className="crate-download">
        <span role="status">
          Downloading & reading {Math.min(p.done + 1, p.total).toLocaleString()} of {p.total.toLocaleString()} ·{' '}
          {formatSize(p.doneBytes)} of {formatSize(p.totalBytes)}
        </span>
        <progress max={p.total} value={p.done} aria-label="Download & read progress" />
        <button type="button" className="button crate-fix" disabled={cancelling} onClick={cancelDownload}>
          {cancelling ? 'Cancelling…' : 'Cancel'}
        </button>
      </div>
    )
  }
  if (files === 0 && !p && !error) return null
  return (
    <div className="crate-download">
      {files > 0 && (
        <>
          <span>{filesAndSize(files, bytes)} only in the cloud: tags not read yet.</span>
          <button
            type="button"
            className="button crate-fix pl-primary"
            disabled={readOnly !== null}
            title={readOnly ?? 'Download every file listed here and read its tags'}
            onClick={() => void downloadAndRead(null)}
          >
            Download & read all…
          </button>
        </>
      )}
      {p && (
        <span role="status" className="small">
          {summary(p)}{' '}
          <button type="button" className="button crate-fix" onClick={clearDownloadSummary}>
            OK
          </button>
        </span>
      )}
      {error && (
        <span role="alert" className="error">
          Download & read stopped: {error}
        </span>
      )}
    </div>
  )
}

/** Opens the tag-gap checklist. */
function ChecklistButton({ readOnly }: { readOnly: string | null }) {
  async function open() {
    try {
      const fields = await api.gapChecklist()
      openDialog((close) =>
        createElement(ChecklistDialog, {
          initial: fields ?? [],
          close,
          onSave: async (list: string[]) => {
            await api.setGapChecklist(list)
            showToast('Saved the checklist')
          },
        }),
      )
    } catch (e) {
      showToast(`Couldn't read the checklist: ${e}`)
    }
  }
  return (
    <button
      type="button"
      className="button crate-fix"
      disabled={readOnly !== null}
      title={readOnly ?? 'Which empty fields count as gaps'}
      onClick={() => void open()}
    >
      Checklist…
    </button>
  )
}

/** A registered extra group (groups.ts), under the same kind of header. */
function ExtraGroup({ group, readOnly }: { group: CrateGroup; readOnly: string | null }) {
  const count = group.useCount()
  return (
    <Collapsible id={group.id} title={group.title} count={count} openAtFirst={false}>
      {group.render({ readOnly })}
    </Collapsible>
  )
}
