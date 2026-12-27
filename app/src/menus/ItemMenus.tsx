// Draws the menu opened with `openItemMenu` (items.ts). Mounted once, in the shell.
import { EntityMenu } from './EntityMenu'
import { closeItemMenu, useOpenItemMenu } from './items'
import { SongMenu } from './SongMenu'

export function ItemMenus() {
  const open = useOpenItemMenu()
  if (!open) return null
  const { id, item, at } = open
  const onClose = () => closeItemMenu(id)
  if (item.kind !== 'song') return <EntityMenu key={id} entity={item} at={at} onClose={onClose} />
  return <SongMenu key={id} songs={[item.id]} row={item.row} playing={item.playing} at={at} onClose={onClose} />
}
