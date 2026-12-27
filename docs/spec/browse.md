# Browse views and entity pages

How the Library is browsed: the Home, Artists, Albums, Genres and Styles tabs, and the Artist, Album, Genre, Style and Song pages. The direction comes from the decision on [Navigation and look](https://github.com/dorianclay/OpenTransorma/issues/7); this page records what was built and the choices the decision left open. Code: `crates/opentransorma-core/src/browse/` (queries), `app/src-tauri/src/browse.rs` (commands), `app/src/browse/` (views).

## What every view shares

- **Read from the Library Database only.** Views never open files, except to show the artwork embedded in a local Song (never a cloud-only or Missing one: reading it would download it).
- **Fast on a 100k-Song Library.** The grids and a Genre's or Style's Songs are read 200 at a time and drawn only while in view, like the Files tab. Measured on a generated 100k-Song Library (10k Albums, 8k Artists; release build, macOS): every grid page, page header and Home under 50 ms; playing a 20k-Song Genre about 135 ms, and Info on it about 170 ms (on an Album or Artist about 15 ms). The benchmark is the ignored test `browses_100k_songs_quickly`.
- **Up to date.** Views read again when Songs change (the `songs-changed` event), at most once a second.
- **Addressed by name.** Pages are opened by jump-links, which name an Artist, Genre or Style, or an Album by Album Artist and title; names are compared folded, like the Facet keys. A link made from a whole Artist Tag (`A, B`, as the Song table shows it) opens its first Artist when no Artist has the whole name.
- **Play and Shuffle play** start the Queue from the page (an Album, Artist, Genre or Style source), so album gain applies on an Album page. **Add to queue** beside them appends the page's Songs, in the same order, to the end of the Queue without replacing it, and says how many it added. Double-clicking a Song (or Enter on it) plays the page in the order shown, from that Song; a click only selects it (see [Song rows](README.md)). Every item has a right-click menu: see [Right-click menus](#right-click-menus).

## Cloud-only Songs that haven't been read

Their Tags aren't known, so they belong to no Artist, Album, Genre or Style: they never appear in a Facet view, on Home, or in what an Album, Artist, Genre or Style page plays. Every view checks this itself (`tags_state <> 'pending'`), not only through the derived Facet rows. They appear in **Files** (the tree of every Song by folder: there is no separate Songs tab) with a **Cloud-only** badge and their file name as the title, and they have a Song page. Song counts on tiles are taken from the Facet rows alone, which only exist once a Song's Tags are known.

## Home

Shelves of tiles, each hidden when empty (except Recently played, which says what will appear there):

- **Recently added:** the 12 Albums with the most recently found Songs. Song ids are UUID v7, so the newest Songs are read in id order; only the newest 5,000 are looked at.
- **Recently played:** the 12 Albums played most recently (from the newest 5,000 Plays).
- **Genres:** the 12 Genres with the most Songs.

Each shelf is one row that scrolls sideways inside the page; Home is never wider than the window.

With nothing to browse, Home leads to adding music instead. With no Library open, it offers **Choose root folder…**. With an open Library that has no Songs at all, it offers **Change root folder…**. Both open the same folder chooser as Files and then show Files. Once the Library has Songs, even ones whose Tags aren't read yet, the button goes away and Home only says the shelves will fill in as Tags are read.

## Grids

Artists, Genres and Styles are sorted by name; Albums by title, then Album Artist. A tile shows the name and a Song count (Albums: Album Artist and year). Album tiles show the embedded artwork of the Album's first local Song (by disc and track); other tiles, and Albums without artwork, show initials. Artist, Genre and Style tiles are round, Album tiles square.

A grid has as many columns as fit tiles at least 160 px wide, and the tiles grow so each row fills the view's width; a tile is never wider than 250 px (in a view narrower than two minimum tiles, the tiles get smaller rather than wider). Rows are as tall as their tiles, so the drawn-in-view rows stay right as the window is resized (`app/src/browse/grid.tsx`).

## Entity pages

Each opens with a full-width header: artwork or initials, kind, name, a summary line, and its buttons. A page whose entity has no Songs (a stale link) keeps its header and says so.

- **Artist:** **Albums** (whose Album Artist they are), then **Appears on** (other Albums with Songs of theirs: compilations, guest spots), both by year (undated last) then title; then **Singles & Loose Tracks** (their Songs with no Album), by title. An Artist's Songs are those where they are an Artist or Album Artist, plus every Song on an Album whose Album Artist they are. Play order is the page's: their Albums' Songs, their own Songs on the Albums they appear on, then Singles & Loose Tracks. "Various Artists" has a page through its compilations.
- **Album:** Album Artist (a jump-link), year, Song count and total time; its Songs by disc, track, then title. Compilations are labelled so.
- **Genre and Style:** the 24 Artists with the most Songs in it as chips, then every Song, Album by Album (by Album key, disc, track), then Songs with no Album.
- **Song:** its Artists and Album as jump-links and its duration; **Play next**, **Add to queue**, **Add to playlist…**; **Appears on** (every Album its Recording is on, its own first); its Genres, Styles, file location (a jump-link to its folder in Files) and status; the other copies of its Recording, each with **Unlink** (#128: `recordings::unlink` for the pair, so the copy becomes a different Recording; its toast has **Undo**, which puts back the decision it replaced; off in a read-only Library); **Other versions** (#129: Songs of the Recordings version-linked to its own, directly or through other versions, by Title: each with its version label as a badge ("Extended Mix", taken from the end of its Title), its Album as a jump-link or "on no album", a link to its page, and **Unlink** when linked to this Song's Recording directly; with **Link a version…**, which searches the Library, starting from the Title without its labels, for a Song to link; both toasts have **Undo**; off in a read-only Library; shown with a short hint when there are none); and every cached Tag. A Song page opens from a Song row's menu or from the title in the now-playing panel.

## Right-click menus

Right-clicking an item opens the app's menu for it, never the webview's own (open link, copy image…), which is suppressed everywhere, dialogs and empty space included. Only text fields keep it, for cut, copy and paste. There is one shared menu per type of item, so an Album offers the same wherever it is shown (#176; `app/src/menus/`).

**Album, Artist, Genre and Style** (`EntityMenu.tsx`): on tiles, chips, page headers, search results (the drop-down and the results page) and jump-links that stand alone.

- **Play** · **Shuffle play**: as on its page.
- **Play next** · **Add to queue** · **Add to playlist…**: its Songs, in the order its page shows them.
- **Info**.
- Albums only: **Go to artist** (the Album Artist) · **Edit album…** · **Look up online…**.

There is no bulk tag editing for an Artist, Genre or Style: a slip could rewrite hundreds of files. Links and search results know only names, so the core finds the key, the way the page does (`browse::resolve`: folded, a whole Artist Tag finding its first Artist), and the Songs are only read once something is chosen. A stale link says that nothing is left in the Library.

**Info** (`browse::info`) is a small read-only dialog: number of Songs, total length, years, Genres and Styles (the 12 most used, then how many more), play count, last played, date added (first to last, when its Songs were found on different days), file formats with how many Songs have each, and for an Album its folder: the one that holds all its files ("CD1" and "CD2" are in the Album's), or each of them when they share none. Everything comes from the Library Database; no file is read or downloaded, nor by opening any menu.

**Song** (`SongMenu.tsx`): on every Song list's rows, links to a Song, its page's header and search results, for one Song or the selection in the order shown.

- **Play**: what a double-click does, playing the list from that Song. For a selection, or a Song that isn't in a list, only those Songs (Queue source `songs`).
- **Play next** · **Add to queue** · **Add to playlist…**.
- For one Song only: **Go to album** (with the Song highlighted) · **Go to artist** (its first) · **Show song details** · **Show in Files** (the Files tab) · **Show in Finder** (**Show in Explorer** on Windows, **Show in file manager** on Linux, where its folder is opened). A file that is gone is reported in a toast.
- **Edit tags…** · **Look up online…** · **Add to housekeeping crate…**.
- In a Playlist, **Remove from playlist**; in the Queue, **Remove from queue** ([Queue](queue-and-playback.md#in-the-right-sidebar)).

**Go to album** and **Go to artist** are off for a Song without one, and **Play** and **Show in Finder** for a Missing Song. A link inside a Song row (the Artist's name) opens the Song's menu and keeps a multi-Song selection. The playing Song, in the player bar and the Details tab, has the menu without Play and Play next; its Artist, Album, Genre and Style links have their own.

**Every menu** also opens with the menu key or Shift+F10 on whatever has the focus (in the search drop-down, on the picked result), takes the focus, and gives it back when it closes. It is moved to stay inside the window, and scrolls when it is taller. In a read-only Library everything that would change it (Add to playlist…, Edit…, Look up online…, Add to housekeeping crate…, Remove from playlist) is off. Playlists and Playlist folders have [their own menus](playlists.md).

## Opening a Song

Choosing a Song in the search drop-down, or clicking the playing Song's title or artwork in the player bar, **opens** it rather than playing it (`app/src/browse/openSong.ts`). A Song on an Album opens that Album's page with the Song highlighted: its row is selected, scrolled into view (centred) and focused, so Enter plays from it. The Album route carries the Song (`{ view: 'album', artist, title, song }`, path `/album/<artist>/<title>?song=<id>`), so Back returns to the same highlighted row. A Song on no Album (Singles & Loose Tracks, a cloud-only Song whose Tags aren't read) opens its Song page. Song rows on pages play on a double-click or Enter.

## Files

The Files tab is one collapsible tree of the Root Folder (#132; `app/src/views/FileTree.tsx`, data in `app/src/folder.ts`), replacing the breadcrumbs, subfolder chips and flat list of every Song in a folder.

- **Starts collapsed:** one row, the Root Folder, with its name and song count. Expanding a folder shows its subfolders first (by name, case ignored, each with its song count, subfolders included), then the Songs directly in it (by path), one level further indented. Song rows keep the Song columns: title (the file name until Tags are read), Artist (a jump-link), Album, time and file name, with the Cloud-only badge and Missing, Unresolved or Unimportable marked.
- **Remembered:** which folders are expanded is kept on this device, per Library (`localStorage` key `files.expanded`). A folder inside a collapsed one stays expanded for when its parent opens again. Back and Forward also bring back where the tree was scrolled, once the expanded folders are listed (see [Back and Forward](README.md)).
- **Loaded per folder:** a folder's listing (`folder_listing`: its subfolders with counts, and how many Songs are directly in it) is read when it is expanded; its Songs are read 200 at a time as their rows come into view (`folder_page`, the Songs directly in the folder). The tree is drawn virtualized, and laid out as a list of segments (a folder row, or a run of one folder's Song rows), so a 100k-Song tree is never 100k objects. The queries read only the folder's range of the `song_path` index. Measured on a generated 100k-Song Library (8k Artist folders at the root, 10k Album folders, a folder of 5k files, 50 loose files; release build, macOS): the root folder's listing about 8 ms, its loose files about 10 ms, any other listing or page under 4 ms, playing the 5k-file folder about 3.5 ms. The benchmark is the ignored test `files_tree_of_100k_songs_is_quick`.
- **Playing:** double-clicking a Song row (or Enter on it) replaces the Queue with the Songs directly in its folder, in the order shown, from that one (`queue_play_folder`). A click on a Song row only selects it. A single click on a folder row expands or collapses it (a double-click toggles it once, not open and shut).
- **Selection and the row menu** work as in every Song list: a click selects a Song, Cmd/Ctrl-click and Shift-click add to the selection (folder rows are not selected), the [Song menu](#right-click-menus) acts on the selected Songs still in view, in the order shown, and Songs can be dragged onto a Playlist.
- **Keyboard** (a `treegrid`): Up and Down move between rows, Home and End go to the first and last; Right expands a folder, or on an expanded one goes to its first row; Left collapses an expanded folder, or goes to the folder above; Enter plays a Song and Space selects it; either expands or collapses a folder; the menu key or Shift+F10 opens a Song's menu.
- **Showing a Song or folder:** the Files route can carry one (`{ view: 'files', song }`, path `/files?song=<id>`, or `{ view: 'files', folder }`). The folders down to it are expanded, and its row is scrolled into view (centred) and focused; a Song is also selected. **Show in Files** in the Housekeeping Crate shows the Song (`file_position` gives its folder and its position among the Songs there); folder jump-links (the Song page, the now-playing panel, a Song table's File column) show the folder.
- **Refresh:** when Songs change, the listings of the expanded folders in view and the pages in view are read again; what is shown stays until the new answers arrive, so nothing collapses or jumps.
- **Import:** the top of the tab, under the scan progress, is kept for the drop area for importing files (the Import ticket); until that exists, dropping is not offered.
