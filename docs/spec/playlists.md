# Playlists and Playlist folders

Spec for v1. Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md). Storage is in [Library Database](library-database.md) and import in [Scanning](scanning.md); Playlists live in the left sidebar chosen in the navigation decision.

## Structure

- **Folders** nest **to any depth**. Each Playlist and each folder has exactly **one** parent, or sits at the top level.
- **Imported playlists** (`.m3u`/`.m3u8` from the Root Folder) land in an **Imported** folder, with subfolders mirroring where the files sit in the Root Folder. Afterwards they can be moved anywhere.
- **Kinds:** every Playlist has a `kind`. v1 has only `manual`. `smart` (rule-based, with stored rules) is later work, and the field exists so it can be added without a migration.

## Adding and ordering

- **Ways to add Songs:**
  - drag and drop onto a Playlist in the sidebar
  - **Add to playlist…** on any Song or selection, listing recent Playlists plus **New playlist**
  - **Save queue as playlist** from the right sidebar
- **Duplicates are allowed.** Adding a Song that's already there asks "Already in *name* · Add anyway / Skip".
- **Manual order:** each Playlist keeps its own order, changed by dragging.
- **Sorting:** clicking a column or sort option sorts **the view only**.
  - **Apply this order** makes the sorted order the Playlist's own. It first saves the previous hand order.
  - **Restore previous order** brings back the saved hand order. Songs added since are appended at the end, and Songs removed since stay removed.
  - Only the most recent hand order is kept, not a history. That's one list of Song IDs per Playlist, so storage and speed costs are negligible.
- **Missing Songs** keep their position, are shown greyed with a **Missing** badge, are skipped during playback, and are listed in the Housekeeping Crate.

## Playing a folder

**Play** or **Shuffle play** on a folder queues every Playlist inside it, subfolders included, in sidebar order. A Song that appears in several of them is queued **once**, at its first appearance.

## Deleting

- **Folder with contents:** a dialog offers **Move contents out** (the default) or **Delete everything**, followed by an Undo toast.
- **Single Playlist:** deleted with an Undo toast.

## Export

- **Playlist:** written as a **UTF-8 `.m3u8`** with `#EXTM3U` and `#EXTINF:<seconds>,<artist> - <title>`. Paths are relative to where the file is saved.
- **Folder:** the user chooses one of two layouts:
  - **One file per Playlist**, with subfolders mirroring the folder tree.
  - **One combined playlist**: every Playlist inside, in sidebar order, as a single `.m3u8`. Duplicates are removed by default, the same rule as playing a folder, with a checkbox to keep them.
- **No automatic syncing** with `.m3u` files on disk in v1. Imports come in once, and the Housekeeping Crate offers re-import when the file changes. Opt-in auto-sync is later work.

## Storage additions

- `playlist.kind`: `manual` in v1; `smart` later, with a `rules` field.
- `playlist.previous_order`: the saved hand order, as an ordered list of Song IDs, or empty.

## Details settled while building v1

Where the rules above were silent, v1 does this:

- **Sidebar order:** inside a folder (or the top level), its folders come first, then its Playlists, each in their own hand order. Playing, exporting and combining a folder all follow this order.
- **Moving:** drag a Playlist onto a folder to move it in (at the end), or onto another Playlist to put it just before it. A folder dropped on the top quarter of another folder goes just before it; anywhere else on the row, into it. Dropping on the empty part of the sidebar moves to the top level. **Move to…** in each item's menu does the same from the keyboard. A folder can't move into itself or its own subfolders.
- **New playlist** from the sidebar lands at the top level, or inside the folder whose menu it came from; from **Add to playlist…** it lands at the top level holding the chosen Songs.
- **Add to playlist…** (in the [menu](browse.md#right-click-menus) of a Song or selection, or of an Album, Artist, Genre or Style, for all its Songs) lists the 5 Playlists this device added to or created most recently (or the first Playlists in sidebar order if there are none yet), a filter to reach any other, and **New playlist…**. Recents are per device and aren't synced.
- **The duplicate question** is asked once per add, for the whole batch. **Add anyway** adds everything; **Skip** adds only the Songs not there yet (and a Song repeated in the batch once).
- **Save queue as playlist** saves every entry the Queue shows, in order (the played ones it keeps included), as a new top-level Playlist.
- **Sorting** compares text ignoring case and accents (the same fold as Facets). Songs with no value for the column go last in either direction; ties keep hand order. Clicking a column cycles ascending, descending, hand order. Play from a sorted view queues in the sorted order. While the view is sorted, rows can't be dragged.
- **Restore previous order** uses up the saved order (the button then goes away). Dragging, adding or removing after *Apply this order* keeps the saved order. `previous_order` is stored as a JSON array of Song ids, 32 hex digits each.
- **Deleting a folder** with **Move contents out** puts its folders and Playlists in its parent, after the ones already there. An empty folder is deleted without the dialog. **Undo** (while the toast shows, 8 seconds) puts deleted and moved items back at their old places; Songs removed from the Library since are left out, and an imported Playlist is linked to its playlist file again. If the parent folder was deleted meanwhile, they come back at the top level.
- **Export:** paths use `/` between folders on every OS; a Song on another drive than the saved file is written with its absolute path. A Song with no known duration gets `#EXTINF:-1`; one with no title uses its file name, and one with no Artist has only the title. Missing Songs are written at the path they were last seen at. **One file per Playlist** writes a new folder named after the Playlist folder inside the folder the user picks (`Name (2)` if that exists); characters no OS allows in names become `_`, and two Playlists with the same name in a folder become `Name.m3u8` and `Name (2).m3u8`.
- **Exported files aren't imported back:** an export's second line is `# Exported by OpenTransorma`, a comment other players ignore. A scan skips playlist files carrying it, so an export saved inside the Root Folder doesn't come back as a copy of its own Playlist.
- **Read-only Library:** every change is refused (the controls are disabled, and the core refuses anyway); playing and exporting still work.
- **Playing a folder** records the folder as the Queue's source (`playlistFolder`).
- **The Playlists tab** shows the top level's folders and Playlists, in sidebar order, as cards in the same responsive grid as the Albums grid; a folder's card opens that folder's cards (with a path back), a Playlist's opens the Playlist. Every card has its sidebar item's menu (… button or right-click). A Playlist's card shows a 2×2 collage of the covers of its first four different Albums in hand order (a Song with no Album counts as its own), each Album standing in with the cover Song its tile uses; with fewer than four, the first cover alone; with none, initials. Only present, local files count, so artwork is never read from a cloud-only or Missing file; at most the first 500 entries are looked at, and covers are read only for the cards in view (`playlists::covers`, the `playlist_covers` command). A folder's card shows a folder and how many Playlists and Songs it holds, subfolders included. The sidebar is unchanged.
