// Small UI settings kept across launches on this device (open sidebars, expanded folders…).
import { useEffect, useState } from 'react'

/** Read a value saved with {@link usePersistentState}, falling back if missing or unreadable. */
function load<T>(key: string, fallback: T, valid: (v: unknown) => v is T): T {
  try {
    const raw = localStorage.getItem(key)
    if (raw === null) return fallback
    const value: unknown = JSON.parse(raw)
    return valid(value) ? value : fallback
  } catch {
    return fallback
  }
}

/** Like useState, but kept across launches on this device. */
export function usePersistentState<T>(key: string, fallback: T, valid: (v: unknown) => v is T) {
  const [value, setValue] = useState<T>(() => load(key, fallback, valid))
  useEffect(() => {
    try {
      localStorage.setItem(key, JSON.stringify(value))
    } catch {
      // Storage can be unavailable; the setting then lasts for this session only.
    }
  }, [key, value])
  return [value, setValue] as const
}
