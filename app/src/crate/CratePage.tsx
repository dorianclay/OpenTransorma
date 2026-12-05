// The Housekeeping Crate (docs/spec/housekeeping-crate.md): everything in the Library
// that needs a look, in collapsible sections, most urgent first, each kind of item with
// its fixes. A filter shows the Dismissed items instead, to review or undo. A read-only
// Library shows the Crate with its fixes off.
import { Fragment, createElement, useEffect, useId, useState } from 'react'
import type { ReactNode } from 'react'
import * as app from '../api'
import type { LibraryStatus } from '../api'
import { usePersistentState } from '../persist'
import { openDialog, showToast } from '../playlists/store'
import { filesAndSize } from '../tags/api'
import * as api from './api'
import type { SectionCount, Show } from './api'
import { ChecklistDialog } from './Dialogs'
import { CRATE_GROUPS } from './groups'
import type { CrateGroup } from './groups'
import { KindGroup } from './KindGroup'
import { OPEN_AT_FIRST, SECTION_TITLE, plural, readOnlyReason } from './kinds'
import { useCrate } from './store'
import './crate.css'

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

  const needing = overview ? overview.sections.reduce((n, s) => n + s.active, 0) : 0
  return (
    <section className="page-body crate">
      <h1 className="page-title">Housekeeping Crate</h1>
      {status.state === 'noLibrary' ? (
        <p className="empty muted">Everything in your Library that needs attention will gather here.</p>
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
              {open ? '▾' : '▸'}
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
      {section.section === 'not_read_yet' && show === 'active' && count > 0 && (
        <NotReadYet files={count} bytes={notReadYetBytes} />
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

/** "Download & read", with the count and size first. Not built yet (#111): says it is coming. */
function NotReadYet({ files, bytes }: { files: number; bytes: number }) {
  return (
    <div className="crate-download">
      <span>{filesAndSize(files, bytes)} only in the cloud: Tags not read yet.</span>
      <button type="button" className="button crate-fix" disabled title="Download & read is coming in a later version">
        Download & read
      </button>
      <span className="small muted">Download & read is coming in a later version.</span>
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
