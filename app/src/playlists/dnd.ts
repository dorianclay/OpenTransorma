// Drag and drop payloads: Songs (onto a Playlist), rows of one list (reordering a
// Playlist), and sidebar items (moving Playlists and folders). Browsers only reveal
// the types while dragging, so drop targets check those and read the data on drop.

export const SONGS = 'application/x-opentransorma-songs'
export const ROWS = 'application/x-opentransorma-rows'
export const ITEM = 'application/x-opentransorma-playlist-item'

export type RowsPayload = { list: string; indexes: number[] }
export type ItemPayload = { type: 'folder' | 'playlist'; id: string }

export function carries(data: DataTransfer, type: string): boolean {
  return Array.from(data.types).includes(type)
}

export function read<T>(data: DataTransfer, type: string): T | null {
  try {
    const raw = data.getData(type)
    return raw ? (JSON.parse(raw) as T) : null
  } catch {
    return null
  }
}

export function write(data: DataTransfer, type: string, value: unknown) {
  data.setData(type, JSON.stringify(value))
}
