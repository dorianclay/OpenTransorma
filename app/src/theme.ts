// Theme: light paper or warm charcoal. By default the app follows the OS
// setting live (pure CSS, see index.css); the user can pin one of them.
// The choice is kept per device. It lives in localStorage until device
// settings (device.json, see docs/spec/library-database.md) are wired up.
import { useCallback, useEffect } from 'react'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { usePersistentState } from './persist'

export type ThemeChoice = 'system' | 'light' | 'dark'

const ORDER: ThemeChoice[] = ['system', 'light', 'dark']

export const THEME_LABEL: Record<ThemeChoice, string> = {
  system: 'Match system',
  light: 'Light',
  dark: 'Dark',
}

const isThemeChoice = (v: unknown): v is ThemeChoice => ORDER.includes(v as ThemeChoice)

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

export function useTheme() {
  const [theme, setTheme] = usePersistentState<ThemeChoice>('opentransorma.theme', 'system', isThemeChoice)
  useEffect(() => {
    const root = document.documentElement
    if (theme === 'system') delete root.dataset.theme
    else root.dataset.theme = theme
    setWindowTheme(theme)
  }, [theme])
  const cycle = useCallback(() => setTheme((t) => ORDER[(ORDER.indexOf(t) + 1) % ORDER.length]), [setTheme])
  return { theme, cycle }
}
