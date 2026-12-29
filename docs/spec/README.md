# OpenTransorma v1 spec

Ready to be broken into build issues. Vocabulary is in [`GLOSSARY.md`](../../GLOSSARY.md), and decisions that are hard to reverse are in [`docs/adr/`](../adr/). The decision trail is the [wayfinder map](https://github.com/dorianclay/OpenTransorma/issues/1).

## Sections

- **[Library Database](library-database.md):** storage, Snapshot and lease, schema, versioning.
- **[Scanning and change detection](scanning.md):** first scan, cloud-only files, staying in step, matching moved files, playlist import.
- **[Search](search.md):** what is searched, folding, queries and ranking, "did you mean", keeping the index up to date.
- **[Tag editing](tag-editing.md):** what can be edited, where editing happens, multi-value fields, the write guard.
- **[Import](import.md):** dropping files, staging and preparing them, duplicates, copying them into the Root Folder.
- **[Queue and playback](queue-and-playback.md):** the Queue, shuffle and repeat, gapless playback, normalization, what counts as a Play.
- **[Playlists and Playlist folders](playlists.md)**
- **[Browse views and entity pages](browse.md)**
- **[Housekeeping Crate](housekeeping-crate.md)**
- **[Looking up missing Tags and covers online](metadata-lookup.md):** MusicBrainz, the Cover Art Archive and Discogs; what is sent, matching, suggestions.
- **[Last.fm](lastfm.md):** the user's own API key, connecting in Settings, which Plays are sent and when, now playing.
- **[Waveform in the player bar](waveform.md):** the optional waveform in the seek bar's place, seeking with it, and the user's choices.
- **[Packaging, signing and updates](packaging.md):** bundles, signing, updates, CI and releases, and the log file (Settings → Diagnostics).
- **[Post-v1 fit check](post-v1-fit.md):** later features, the hooks built into v1, and warnings for later work.

**UI direction:** search-first shelves with tabs and a bottom player bar, plus a left sidebar (Playlists) and a right sidebar (Details and Queue tabs) that can be opened and closed. Light-paper theme with a warm-charcoal dark theme that follows the OS. See the decision on [Navigation and look](https://github.com/dorianclay/OpenTransorma/issues/7) and the throwaway prototype on the `prototype/navigation` branch.

The top bar holds only the Playlists toggle, Back and Forward on the left, Settings and the right sidebar's toggle on the right, and the search box filling all the width between them; no app name (the window title has it). Light or dark is chosen in Settings → **Appearance**: System (the default, following the OS as it changes), Light or Dark, kept per device. Notices (a Song the player skipped, an action that failed) appear as toasts over the page above the player bar, never as a bar that moves the page: in plain words naming the Song, with a link to where it can be looked into (its Song page, or the Housekeeping Crate for Unimportable and Missing Songs), the raw error only under **Details**, a dismiss button, and they go away by themselves.

**Icons** (#159, `app/src/shell/Icon.tsx`): every icon in the app is from [Heroicons](https://heroicons.com) v2, solid style, 24 px set (MIT licence, © Tailwind Labs; the `@heroicons/react` package, one import per icon so only those used are bundled). They fill with the current text colour, at the sizes and with the labels they had. Back/Forward are ChevronLeft/ChevronRight, search MagnifyingGlass, play/pause Play/Pause, previous/next Backward/Forward, shuffle ArrowsRightLeft, repeat ArrowPathRoundedSquare, volume SpeakerWave (SpeakerXMark at no volume), Queue QueueList, Settings Cog6Tooth, folder Folder, close XMark, the Queue's drag handle Bars2, disclosure chevrons ChevronRight/ChevronDown, and the sort order ArrowUp/ArrowDown. Two have no Heroicon and are composed from Heroicons parts: the **sidebar toggles** are the Window icon turned on its side so its title strip becomes a sidebar on the left or right edge, and **repeat one** is the repeat loop with a "1" in the middle, drawn at the set's 1.5 stroke.

**App icon** (#155, `app/src-tauri/src/app_icon/`, Settings → Appearance → **App icon**): a pixel-art milk crate of records (option A of the logo round). Its source is `app/src-tauri/icons/source/crate-icon.json`: a 32×32 grid whose crate pixels name a role (lit top, left face, right face, inner wall, holes, outline) and whose record pixels keep their own colours, plus the preset crate palettes. Every icon is drawn from it by one piece of Rust (`app_icon::art`): the crate palette swapped in, scaled nearest-neighbour (by whole pixels where the size allows; averaged down below 32 pixels).

- **Bundled icons** (`app/src-tauri/icons/`: the PNGs, `icon.icns`, `icon.ico`) are the default, a blue crate with no tile, generated from the source with `cargo test -p opentransorma --lib app_icon::bundle::regenerate -- --ignored`. A test fails when they no longer match the source.
- **Crate colour:** blue (the default), red, yellow, black or green, each with its own hand-picked shades, or a custom colour: it becomes the left face, and the lit top, the shaded right face, the inner walls, the holes and the outline are derived from it in HSL with the steps the presets use.
- **Tile behind the icon:** off by default. When on, the crate sits on a macOS-style rounded square with the standard margin (100 of 1024 on each side), the crate inset to 80% of the tile; tile colours orange (the logo round's option D tile), white, charcoal, sky blue and pink, each a gentle top-to-bottom gradient, or a custom colour.
- A **live preview** at a large and a small size, drawn by the same Rust code.
- Kept per device (`device.json`, `"appIcon"`) and applied at once and at every start: the Dock icon on macOS (`NSApplication.applicationIconImage`; the default gives the Dock back the bundle's icon), the window's icon (title bar, taskbar) on Windows and Linux. Finder and Explorer always show the bundled default, and Settings says so in the platform's words.
- **The Dock while the app isn't running** (macOS, #157): a kept-in-Dock OpenTransorma shows the chosen icon before launch, after quitting and after a restart, through a Dock tile plug-in (`app/src-tauri/docktile/`, an `NSDockTilePlugIn` the Dock loads from `Contents/PlugIns/OpenTransormaDockTile.docktileplugin`, named by `NSDockTilePlugIn` in the app's Info.plist). The plug-in runs in the Dock's process, so the running app leaves it the icon in the app's own preferences domain (`io.github.dorianclay.opentransorma`, key `DockTileIcon`: the 1024px PNG, written through `cfprefsd`, which the Dock can read like any app's defaults), at every start and on every change, and posts the distributed notification `io.github.dorianclay.opentransorma.DockTileIconChanged` so the plug-in redraws at once (`app_icon/dock_tile.rs`). The default removes the key, and the plug-in leaves the Dock to the bundle's icon. The app bundle is never modified, so its signature stays valid. How it's built and signed: [Packaging](packaging.md#the-dock-tile-plug-in-macos). **Test by hand** (automated tests can't reach the Dock): install the built app in Applications, open it, choose a non-default icon in Settings, keep it in the Dock (Options → Keep in Dock), quit: the Dock icon stays the chosen one; log out and in (or restart): still the chosen one. Choose the default again, quit: the bundle's icon.

**Song rows** follow one rule in every Song table (Files, the Album, Artist, Genre and Style pages, search results, Playlists; #136, `app/src/views/SongTable.tsx` and `FileTree.tsx`): a click selects the row (Cmd/Ctrl-click adds or removes one, Shift-click selects a range), and a **double-click or Enter plays** from that Song with the page's Queue source. Space on a focused row selects it. The pages' Play and Shuffle play buttons stay.

**Back and Forward restore the scroll position** (#137, `app/src/scroll.ts`): each history entry keeps, for the app session, where its page was scrolled: the page itself, the Home shelves (sideways), and each virtualized list (the Song tables, the grids, the Files tree) by its first visible row and how far into it. Going Back or Forward to the entry puts them back once the page's data has loaded, so a virtualized list lands on the same rows; when content still arrives after that (a Crate section's items), it keeps trying for up to two seconds, until the user scrolls. A new navigation, even to a page visited before, starts at the top. A page opts in with `useScrollRestore(key, ready)`; the router keys snapshots by history entry, not route. A Song a route highlights (an Album opened from search, Show in Files) is selected again but not scrolled to when a position is restored.

## Rules that apply everywhere

1. **Tags are the ground truth.** The Library Database caches them and owns only what files can't hold.
2. **DJ Data is never altered.** Every tag write goes through the write guard.
3. **Never download cloud-only files without asking**, except to play them.
4. **Never open the Snapshot as a live database** ([ADR 0002](../adr/0002-library-database-snapshot-layout.md)).
5. **Every core API call names its Library** (hook H1): the Rust core has no global "current Library".
6. **Nothing the user decided is lost on rescan.** Derived data can be rebuilt; user decisions are stored.
