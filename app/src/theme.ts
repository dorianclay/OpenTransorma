// Appearance: light paper or warm charcoal. By default (System) the app follows the
// OS setting live: pure CSS (`prefers-color-scheme`, see index.css) for the page, and
// `setTheme(null)` hands the native window chrome back to the OS. The user can pin
// Light or Dark in Settings.
//
// The choice is kept per device. It lives in localStorage (the same key and format the
// old top-bar toggle used, so a choice made there carries over) until device settings
// (device.json, see docs/spec/library-database.md) are wired up. One store, so Settings
// and the shell agree without passing it down.
import { useEffect, useSyncExternalStore } from 'react'
import { getCurrentWindow } from '@tauri-apps/api/window'

export type ThemeChoice = 'system' | 'light' | 'dark'

export const THEME_CHOICES: ThemeChoice[] = ['system', 'light', 'dark']

export const THEME_LABEL: Record<ThemeChoice, string> = {
  system: 'System',
  light: 'Light',
  dark: 'Dark',
}

export const THEME_KEY = 'opentransorma.theme'

const isThemeChoice = (v: unknown): v is ThemeChoice => THEME_CHOICES.includes(v as ThemeChoice)

function load(): ThemeChoice {
  try {
    const raw = localStorage.getItem(THEME_KEY)
    const value: unknown = raw === null ? null : JSON.parse(raw)
    return isThemeChoice(value) ? value : 'system'
  } catch {
    return 'system'
  }
}

// Read from storage each time (a short string, and a string compares equal to
// itself, as useSyncExternalStore needs), so nothing here can go stale.
const subscribers = new Set<() => void>()

export function setThemeChoice(choice: ThemeChoice) {
  try {
    localStorage.setItem(THEME_KEY, JSON.stringify(choice))
  } catch {
    // Storage can be unavailable; the choice then can't be kept.
  }
  subscribers.forEach((notify) => notify())
}

function subscribe(notify: () => void) {
  subscribers.add(notify)
  return () => subscribers.delete(notify)
}

/** This device's Appearance choice. */
export function useThemeChoice(): ThemeChoice {
  return useSyncExternalStore(subscribe, load, load)
}

/** Match the native window chrome (title bar) to the theme, where the platform allows it. */
function setWindowTheme(choice: ThemeChoice) {
  try {
    getCurrentWindow()
      .setTheme(choice === 'system' ? null : choice)
      .catch(() => {})
  } catch {
    // Not running inside Tauri (tests, plain browser).
  }
}

/** Applies the Appearance choice to the page and the window. Called once, by the shell. */
export function useApplyTheme() {
  const theme = useThemeChoice()
  useEffect(() => {
    const root = document.documentElement
    if (theme === 'system') delete root.dataset.theme
    else root.dataset.theme = theme
    setWindowTheme(theme)
  }, [theme])
}
