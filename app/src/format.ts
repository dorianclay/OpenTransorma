// Formatting values for display.

/** A duration as m:ss, or h:mm:ss from an hour; '' when unknown. */
export function formatDuration(ms: number | null): string {
  if (ms === null) return ''
  const total = Math.round(ms / 1000)
  const h = Math.floor(total / 3600)
  const m = Math.floor((total % 3600) / 60)
  const s = String(total % 60).padStart(2, '0')
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${s}` : `${m}:${s}`
}
