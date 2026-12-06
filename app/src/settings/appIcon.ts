// Typed wrappers over the app icon's commands in app/src-tauri/src/app_icon/mod.rs
// (#155). The icon is drawn in Rust only (preview included), so its palettes live there.
import { invoke } from '@tauri-apps/api/core'

/** A preset's name (`blue`, `orange`…) or a custom colour, `#rrggbb`. */
export type IconColour = string

export type AppIconSettings = {
  crateColour: IconColour
  /** No tile: `null`. */
  tile: IconColour | null
}

/** A preset and the colour its swatch shows (a tile's: top to bottom). */
export type Swatch = { name: string; colour: string; bottom?: string }

export type AppIconView = {
  settings: AppIconSettings
  crates: Swatch[]
  tiles: Swatch[]
  platform: string
}

export const DEFAULT_APP_ICON: AppIconSettings = { crateColour: 'blue', tile: null }

export const isCustom = (colour: IconColour) => colour.startsWith('#')

export const CRATE_LABEL: Record<string, string> = {
  blue: 'Blue',
  red: 'Red',
  yellow: 'Yellow',
  black: 'Black',
  green: 'Green',
}

export const TILE_LABEL: Record<string, string> = {
  orange: 'Orange',
  white: 'White',
  charcoal: 'Charcoal',
  skyBlue: 'Sky blue',
  pink: 'Pink',
}

/** What changes and what doesn't, in the platform's words. */
export function appIconNote(platform: string): string {
  switch (platform) {
    case 'macos':
      return 'The Dock shows it while the app is open. Finder and the Dock before launch show the default icon.'
    case 'windows':
      return 'The window and the taskbar show it while the app is open. Explorer and the Start menu show the default icon.'
    default:
      return 'The window shows it while the app is open. The file manager and the app menu show the default icon.'
  }
}

export const appIconSettings = () => invoke<AppIconView>('app_icon_settings')

export const setAppIcon = (settings: AppIconSettings) => invoke<void>('set_app_icon', { settings })

/** The icon as a PNG data URL, `size` pixels square. */
export const appIconPreview = (settings: AppIconSettings, size: number) =>
  invoke<string>('app_icon_preview', { settings, size })
