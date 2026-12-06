import type { UnimportableCause } from './api'
import { explain } from './unimportable'

/** Why a file can't be imported, what to do, and the technical message under Details. */
export function UnimportableReason({ cause, detail }: { cause: UnimportableCause | null; detail: string | null }) {
  const { why, todo } = explain(cause)
  return (
    <>
      <span className="small">{why}</span>
      <span className="small muted">{todo}</span>
      {detail && (
        <details className="crate-details">
          <summary className="small muted">Details</summary>
          <code className="crate-entry">{detail}</code>
        </details>
      )}
    </>
  )
}
