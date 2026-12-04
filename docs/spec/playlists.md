# Playlists and Playlist folders

Spec for v1. Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md). Storage is in [Library Database](library-database.md) and import in [Scanning](scanning.md); Playlists live in the left sidebar chosen in the navigation decision.

## Structure

- **Folders** nest **to any depth**. Each Playlist and each folder has exactly **one** parent, or sits at the top level.
- **Imported playlists** (`.m3u`/`.m3u8` from the Root Folder) land in an **Imported** folder, with subfolders mirroring where the files sit in the Root Folder. Afterwards they can be moved anywhere.
- **Kinds:** every Playlist has a `kind`. v1 has only `manual`. `smart` (rule-based, with stored rules) is later work, and the field exists so it can be added without a migration.

## Adding and ordering

- **Ways to add Songs:**
  - drag and drop onto a Playlist in the sidebar
  - **Add to Playlist…** on any Song or selection, listing recent Playlists plus **New Playlist**
  - **Save Queue as Playlist** from the right sidebar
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
