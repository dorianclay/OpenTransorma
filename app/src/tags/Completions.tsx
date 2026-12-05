// Completions while typing in a Tag field (docs/spec/tag-editing.md, "Completions"):
// the values the Library already has for the field, from `tags_completions`, in a list
// under the input. Up/Down choose, Enter or Tab take the chosen one (Tab the first if
// none is chosen), Escape closes the list. Used by single-value fields and by the input
// that adds a chip.
import { useEffect, useId, useRef, useState } from 'react'
import type { InputHTMLAttributes, KeyboardEvent } from 'react'
import * as tags from './api'
import type { Completion } from './api'

/** How long typing must pause before asking, and how many values to show. */
export const COMPLETION_PAUSE_MS = 80
export const COMPLETION_LIMIT = 8

type Props = Omit<InputHTMLAttributes<HTMLInputElement>, 'value' | 'onChange'> & {
  /** The field whose Library values are suggested; null for none. */
  field: string | null
  value: string
  onChange: (text: string) => void
  /** A suggestion was taken. */
  onAccept: (value: string) => void
  /** Values not to suggest (a chip field's chips), compared folded. */
  exclude?: string[]
}

const folded = (v: string) => v.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase().trim()

export function CompletingInput({ field, value, onChange, onAccept, exclude = [], onKeyDown, onFocus, onBlur, ...rest }: Props) {
  const listId = useId()
  const [found, setFound] = useState<{ typed: string; items: Completion[] } | null>(null)
  const [active, setActive] = useState(-1)
  const [open, setOpen] = useState(false)
  const asked = useRef(0)
  const typed = value.trim()

  useEffect(() => {
    const mine = ++asked.current
    if (!field || !typed || !open) return
    const timer = setTimeout(() => {
      tags.completions(field, typed, COMPLETION_LIMIT + exclude.length, true).then(
        (items) => {
          // Overtaken by a newer request (here, or skipped by the Library thread).
          if (mine !== asked.current || items === null) return
          setFound({ typed, items })
          setActive(-1)
        },
        () => {},
      )
    }, COMPLETION_PAUSE_MS)
    return () => clearTimeout(timer)
    // `exclude` only widens the request; asking again for it isn't needed.
    // oxlint-disable-next-line react-hooks/exhaustive-deps
  }, [field, typed, open])

  const skip = new Set(exclude.map(folded))
  const items =
    open && typed && found?.typed === typed
      ? found.items.filter((c) => !skip.has(folded(c.value))).slice(0, COMPLETION_LIMIT)
      : []
  const shown = items.length > 0

  function accept(c: Completion) {
    setOpen(false)
    setFound(null)
    setActive(-1)
    onAccept(c.value)
  }

  function keyDown(e: KeyboardEvent<HTMLInputElement>) {
    if (shown) {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault()
        const step = e.key === 'ArrowDown' ? 1 : -1
        // -1 is the text as typed, between the last suggestion and the first.
        setActive((a) => {
          const next = a + step
          return next >= items.length ? -1 : next < -1 ? items.length - 1 : next
        })
        return
      }
      if (e.key === 'Enter' && active >= 0) {
        e.preventDefault()
        accept(items[active])
        return
      }
      if (e.key === 'Tab' && !e.shiftKey) {
        e.preventDefault()
        accept(items[Math.max(active, 0)])
        return
      }
      if (e.key === 'Escape') {
        // Closes the list, not the editor.
        e.preventDefault()
        e.stopPropagation()
        setOpen(false)
        setActive(-1)
        return
      }
    }
    onKeyDown?.(e)
  }

  return (
    <span className="te-complete">
      <input
        {...rest}
        value={value}
        role="combobox"
        aria-autocomplete="list"
        aria-expanded={shown}
        aria-controls={shown ? listId : undefined}
        aria-activedescendant={shown && active >= 0 ? `${listId}-${active}` : undefined}
        autoComplete="off"
        onChange={(e) => {
          setOpen(true)
          onChange(e.target.value)
        }}
        onKeyDown={keyDown}
        onFocus={(e) => {
          // Have the field's values ready before the first keystroke.
          if (field) tags.completions(field, '', 0, false).catch(() => {})
          onFocus?.(e)
        }}
        onBlur={(e) => {
          setOpen(false)
          onBlur?.(e)
        }}
      />
      {shown && (
        <ul id={listId} role="listbox" className="te-completions" aria-label="Suggestions">
          {items.map((c, i) => (
            <li
              key={c.value}
              id={`${listId}-${i}`}
              role="option"
              aria-selected={i === active}
              className={i === active ? 'active' : undefined}
              // Taken before the input loses focus.
              onMouseDown={(e) => {
                e.preventDefault()
                accept(c)
              }}
            >
              <span>{c.value}</span>
              <span className="muted small">{c.songs}</span>
            </li>
          ))}
        </ul>
      )}
    </span>
  )
}
