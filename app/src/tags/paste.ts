// Pasting an image into the tag editor sets it as the front cover, as *Replace…* does:
// image data on the clipboard (a screenshot, an image copied in a browser) or a copied
// image file. A paste into a text field that brings text stays a text paste.
import type { CoverInput } from './api'

/** The image types a cover may be (as *Replace…* offers), by MIME type. */
export const COVER_TYPES: Record<string, string> = {
  'image/jpeg': 'JPEG',
  'image/png': 'PNG',
  'image/gif': 'GIF',
  'image/bmp': 'BMP',
  'image/tiff': 'TIFF',
}
export const COVER_EXTENSIONS = ['jpg', 'jpeg', 'png', 'gif', 'bmp', 'tif', 'tiff']
/** As the core's `tags::write::MAX_COVER_BYTES`, which checks again. */
export const MAX_COVER_BYTES = 16 * 1024 * 1024

export type Pasted = { cover: CoverInput } | { problem: string }

const KINDS = 'a JPEG, PNG, GIF, BMP or TIFF image'

/** Whether a paste on `target` would put text into it. */
function takesText(target: EventTarget | null): boolean {
  if (target instanceof HTMLTextAreaElement) return true
  if (target instanceof HTMLInputElement) return !['button', 'checkbox', 'radio', 'submit', 'file', 'range', 'color'].includes(target.type)
  return target instanceof HTMLElement && target.isContentEditable
}

function base64(file: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result).replace(/^data:[^,]*,/, ''))
    reader.onerror = () => reject(reader.error)
    reader.readAsDataURL(file)
  })
}

/** A file URL's path, for a copied image file. */
function imageFilePath(data: DataTransfer): string | null {
  const urls = (data.getData('text/uri-list') || '').split(/\r?\n/).filter((l) => l && !l.startsWith('#'))
  for (const url of urls) {
    if (!url.startsWith('file://')) continue
    let path: string
    try {
      path = decodeURIComponent(new URL(url).pathname)
    } catch {
      continue
    }
    // `/C:/…` on Windows.
    if (/^\/[A-Za-z]:\//.test(path)) path = path.slice(1)
    const extension = path.split('.').pop()?.toLowerCase() ?? ''
    if (COVER_EXTENSIONS.includes(extension)) return path
  }
  return null
}

/**
 * What pasting `data` on `target` does to the cover: null when it isn't an image paste
 * (left to the browser), else the new cover, or why the image can't be one.
 */
export function pastedCover(data: DataTransfer | null, target: EventTarget | null): Promise<Pasted> | null {
  if (!data) return null
  if (takesText(target) && data.getData('text/plain')) return null
  const files = [...(data.files ?? [])]
  for (const item of [...(data.items ?? [])]) {
    const file = item.kind === 'file' ? item.getAsFile() : null
    if (file && !files.includes(file)) files.push(file)
  }
  const image = files.find((f) => f.type.startsWith('image/'))
  if (image) {
    const kind = COVER_TYPES[image.type]
    if (!kind) {
      const shown = image.type.slice('image/'.length).toUpperCase()
      return Promise.resolve({ problem: `A ${shown} image can't be the cover: paste ${KINDS}.` })
    }
    if (image.size > MAX_COVER_BYTES) {
      const mb = (image.size / (1024 * 1024)).toFixed(1)
      return Promise.resolve({ problem: `The pasted image is too large (${mb} MB; at most 16 MB).` })
    }
    return base64(image).then(
      (encoded): Pasted => ({ cover: { op: 'pasted', data: encoded, type: image.type, size: image.size } }),
      (): Pasted => ({ problem: "The pasted image couldn't be read." }),
    )
  }
  const path = imageFilePath(data)
  return path ? Promise.resolve({ cover: { op: 'replace', path } }) : null
}
