// Settings → Appearance → "App icon" (#155): the crate's colour (presets or custom), an
// optional tile behind it with its colour, and a live preview. Kept on this device
// (device.json) and applied at once: the Dock icon on macOS, the window's icon on
// Windows and Linux. The preview is drawn by the same Rust code as the icon itself.
import { useCallback, useEffect, useRef, useState } from 'react'
import type { AppIconSettings, AppIconView, IconColour, Swatch } from './appIcon'
import {
  CRATE_LABEL,
  TILE_LABEL,
  appIconNote,
  appIconPreview,
  appIconSettings,
  isCustom,
  setAppIcon,
} from './appIcon'

const CUSTOM = 'custom'

/** A custom colour's input is saved once dragging it has paused this long. */
const SETTLE_MS = 150

type SwatchesProps = {
  label: string
  name: string
  swatches: Swatch[]
  labels: Record<string, string>
  value: IconColour
  onChange: (value: IconColour, soon?: boolean) => void
  customLabel: string
}

function Swatches({ label, name, swatches, labels, value, onChange, customLabel }: SwatchesProps) {
  const custom = isCustom(value)
  // The custom colour last used, so Custom… comes back to it.
  const [lastCustom, setLastCustom] = useState<string | null>(custom ? value : null)
  if (custom && value !== lastCustom) setLastCustom(value)
  const selected = swatches.find((s) => s.name === value)
  return (
    <div className="app-icon-swatches">
      <div role="radiogroup" aria-label={label} className="settings-choices">
        {swatches.map((s) => (
          <label key={s.name} className="swatch-choice">
            <input
              type="radio"
              name={name}
              value={s.name}
              checked={value === s.name}
              onChange={() => onChange(s.name)}
            />
            <span
              className="swatch"
              aria-hidden="true"
              style={{ background: s.bottom ? `linear-gradient(${s.colour}, ${s.bottom})` : s.colour }}
            />
            {labels[s.name] ?? s.name}
          </label>
        ))}
        <label className="swatch-choice">
          <input
            type="radio"
            name={name}
            value={CUSTOM}
            checked={custom}
            onChange={() => onChange(lastCustom ?? selected?.bottom ?? selected?.colour ?? '#808080')}
          />
          <span className="swatch swatch-custom" aria-hidden="true" style={custom ? { background: value } : undefined} />
          Custom…
        </label>
      </div>
      {custom && (
        <input
          type="color"
          className="settings-colour"
          aria-label={customLabel}
          value={value}
          onChange={(e) => onChange(e.target.value.toLowerCase(), true)}
        />
      )}
    </div>
  )
}

export function AppIconSettingsPanel() {
  const [view, setView] = useState<AppIconView | null>(null)
  const [settings, setSettings] = useState<AppIconSettings | null>(null)
  const [previews, setPreviews] = useState<{ large: string; small: string } | null>(null)
  const [error, setError] = useState<string | null>(null)
  // The tile colour to bring back when the tile is turned on again.
  const [lastTile, setLastTile] = useState<IconColour>('orange')

  useEffect(() => {
    appIconSettings()
      .then((v) => {
        setView(v)
        setSettings(v.settings)
        if (v.settings.tile) setLastTile(v.settings.tile)
      })
      .catch((e: unknown) => setError(String(e)))
  }, [])

  // Saving and applying: at once for a click, after a pause while a colour is dragged.
  const pending = useRef<AppIconSettings | null>(null)
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const flush = useCallback(() => {
    clearTimeout(timer.current)
    const next = pending.current
    pending.current = null
    if (next)
      setAppIcon(next).then(
        () => setError(null),
        (e) => setError(String(e)),
      )
  }, [])
  useEffect(() => flush, [flush])

  function change(next: AppIconSettings, soon = false) {
    setSettings(next)
    if (next.tile) setLastTile(next.tile)
    pending.current = next
    clearTimeout(timer.current)
    if (soon) timer.current = setTimeout(flush, SETTLE_MS)
    else flush()
  }

  // The preview follows every change, drawn at twice its size for sharp screens.
  useEffect(() => {
    if (!settings) return
    let gone = false
    const draw = setTimeout(() => {
      Promise.all([appIconPreview(settings, 256), appIconPreview(settings, 64)]).then(
        ([large, small]) => {
          if (!gone) setPreviews({ large, small })
        },
        () => {},
      )
    }, 30)
    return () => {
      gone = true
      clearTimeout(draw)
    }
  }, [settings])

  return (
    <div className="app-icon" aria-labelledby="app-icon-heading" role="group">
      <h3 id="app-icon-heading" className="settings-subheading">
        App icon
      </h3>
      {view && settings && (
        <div className="app-icon-body">
          <div className="app-icon-controls">
            <p className="app-icon-label">Crate colour</p>
            <Swatches
              label="Crate colour"
              name="app-icon-crate"
              swatches={view.crates}
              labels={CRATE_LABEL}
              value={settings.crateColour}
              onChange={(crateColour, soon) => change({ ...settings, crateColour }, soon)}
              customLabel="Custom crate colour"
            />
            <label className="settings-switch app-icon-tile-switch">
              <input
                type="checkbox"
                role="switch"
                checked={settings.tile !== null}
                onChange={(e) => change({ ...settings, tile: e.target.checked ? lastTile : null })}
              />
              Tile behind the icon
            </label>
            {settings.tile !== null && (
              <Swatches
                label="Tile colour"
                name="app-icon-tile"
                swatches={view.tiles}
                labels={TILE_LABEL}
                value={settings.tile}
                onChange={(tile, soon) => change({ ...settings, tile }, soon)}
                customLabel="Custom tile colour"
              />
            )}
          </div>
          <figure className="app-icon-preview" aria-label="Preview">
            {previews && (
              <>
                <img src={previews.large} alt="The app icon, large" width={128} height={128} />
                <img src={previews.small} alt="The app icon, small" width={32} height={32} />
              </>
            )}
          </figure>
        </div>
      )}
      {view && <p className="muted small settings-note">{appIconNote(view.platform)}</p>}
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
    </div>
  )
}
