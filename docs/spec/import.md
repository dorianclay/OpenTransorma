# Import

Spec for v1 (#133, part of #18). Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md). Imported files are read as the [scan](scanning.md) reads them, edited with the editor from [Tag editing](tag-editing.md), checked against the [Housekeeping Crate](housekeeping-crate.md)'s tag-gap checklist and looked up with [online lookup](metadata-lookup.md). Organizing imported files into folders is #134; converting them is #135.

## Decisions from the issue

- **Drop anywhere** on the window, on the Files tab's drop area, or use **Import…** (files) and **Import a folder…**: the files go to the **Import page**.
- **Staging:** dropped audio files are listed on the Import page and nothing enters the Library until the user presses **Import**. Meanwhile they can be tagged (the tag editor, with completions), looked up online, and their Tag gaps and problems are shown as in the Housekeeping Crate.
- **Duplicates:** a file whose audio is already in the Library (same audio key) is flagged "Already in your library" with **Skip** (the default), **Replace** or **Keep both**.
- **Copy, not move:** Import copies the files into the Root Folder (into a folder the user picks there, the Root Folder by default, until #134 places each file); after a successful Import, the app offers to move the originals to the Trash.
- The copies are then read like any scanned file.

## Staging: the user's files are never written

Each Library has its own staging area on this device, in the app-data folder: `import/<library-id>/staged.json` lists the staged files, and `import/<library-id>/files/` holds the app's own copies (`crates/opentransorma-core/src/import/`).

- **Adding** only reads. Folders are searched to any depth; hidden files and folders, packages and symbolic links inside them are skipped, as the scan skips them, and only the scan's audio extensions are taken. A file inside the Library's Root Folder is not staged (the Library has it, or its next scan will), nor is one already staged. Each file is read exactly as the tag readers read a scanned one: Tags, the decode check and the audio key (`scan::read_one`), on up to four threads. A dropped file may be downloaded from a cloud provider by this read: the user asked for it.
- **A file is read where it is until it is first edited.** The first edit (the tag editor, or accepting an online suggestion) copies it into `files/<id>.<ext>`; that copy is what every edit is written to, and what Import copies. The original is only ever read. Why a copy rather than a pending patch applied at Import: the copy goes through the tag editor's own write guard (DJ Data and audio checked, every rule of [Tag editing](tag-editing.md#write-guard-details)) when the user saves, so a write the guard refuses is reported at once, on the Import page, and what the editor shows afterwards is what the file holds; Import itself then only copies bytes. Unedited files take no space in app-data.
- **Staging survives a restart** of the app: `staged.json` is per Library and per device, like the Queue. Only one Library is open at a time, so the Import page shows the open Library's files. A staged file whose original was moved or deleted (and that has no copy yet) is shown as "Its original can no longer be found" and isn't imported.
- **Remove from import** takes files out of staging and deletes their copies; the originals are untouched.
- **Extension points:** each staged file has an optional `destination` (its root-relative path, file name included; #134 sets it per file) and `convert_to` (a target format; #135). Without them the file keeps its name and format and goes into the folder picked for the Import. `convert_to` is refused at Import for now ("Converting files isn't available yet"), and nothing in the UI sets either.

## The Import page

- **Route** `{ view: 'import' }` (`/import`), under the Files tab. `app/src/import/` (`ImportPage.tsx`, `ImportControls.tsx`, `stage.ts`), commands in `app/src-tauri/src/import.rs`.
- **Each file:** its Title (else its file name), Artist, Album, length and format (the codec, else the extension), its file name (the original's path as a tooltip), and "edited" once it has its own copy.
- **Tag gaps:** the Library's tag-gap checklist (`housekeeping::gaps_in`, shared with the Crate) and "No album (a loose track)". **Problems:** a file that can't be played (the scan's Unimportable causes, explained in the Crate's words) is flagged and not imported; Tags read leniently (a damaged MP3) can't be edited, as in the Library.
- **Duplicates:** the Songs with the same audio key (present ones first, Missing ones too), with Skip, Replace or Keep both, stored with the file.
- **Edit tags…** on a file or the selection (or all) opens the tag editor on the staged files: the same fields, chips, completions and cover. Not for staged files: per-Song Separators (a staged file is no Song yet; "Never split this value" still adds a Library-wide Split Exception), the current cover from the Library, and Undo (the original is still there).
- **Look up online…** asks MusicBrainz (and Discogs with the user's token) at once for the selection or all, grouped as lookup groups Songs (one Album's files together, by folded Album and Album Artist; every other file alone), with the same rate limits and cache as the background lookup. It is refused while online lookup is off in Settings. Each file's suggestions are kept with it; **Accept** (or **Accept all**) writes them to its copy through the guard, **Dismiss** drops them.
- **Import into** shows the folder (the Root Folder by default); **Choose folder…** must pick a folder inside the Root Folder (and not a hidden one or a package).
- **Import** is disabled while the Library is open read-only, with the reason in a note; the core refuses too ("the Library is open read-only, so nothing can be imported into it…"). Preparing files still works.

## Import

`import::plan_import` (on the Library thread), then for each file `ImportJob::copy` (a blocking worker), then `import::record_import` (the Library thread), with `import-progress` after each file:

- **Never overwrite:** the copy is written under a hidden name (`.opentransorma-import-*.tmp`, which the scan and the watcher ignore) in the destination folder, then given its name with a hard link, which can't replace a file (or, where the file system has none, a rename after checking the name is free). If the name is taken by a file, or by any Song of the Library (even a Missing one, whose path the scan would match), " (2)", " (3)"… is added before the extension. Folders are created as needed.
- **Read like a scanned file:** the copy is read as the tag readers read one, then recorded as a new Song with the scan's own code: its path, size, modified time and this device's file ID, then Tags, Facets, Album, search document and Recording (`scan::record_imported`, then `read_tags::record`). The watcher, seeing the new file later, finds a Song at that path with the same size and modified time, and does nothing. A copy that can't be read is a Song with pending Tags, read on the next scan.
- **Marked reviewed:** imported Songs don't appear as New in the Housekeeping Crate; they were prepared on the Import page.
- **Replace:** after the copy is made, the old Song's file is moved to the Trash, and the copy becomes that Song (same id, so its Plays, Playlist entries, Recording links and Separator overrides stay), taking the old file's name if the copy had to take another because of it. If the old file can't be moved to the Trash, both are kept and the report says so. A Missing Song can be replaced too (nothing goes to the Trash).
- **Afterwards:** imported files leave staging; skipped and failed ones stay. `songs-changed` (naming the Songs) and `crate-changed` follow. The page shows "*n* imported · *n* skipped · *n* failed: *reason*", **Show in Files**, and **Move the originals to the Trash**: the originals of the files that Import just copied, and only those (the app keeps that list; the page can't name others), each moved to the system's Trash. Files dropped without a path have no original to offer.
- **The Trash:** the `trash` crate (MIT), on macOS through `NSFileManager` (Finder's way would ask the user to let the app control Finder), the Recycle Bin on Windows, the freedesktop.org Trash on Linux. The core takes the Trash as a function, so its tests use a folder.

## Dropping files on the window

The webview keeps HTML5 drag and drop (`dragDropEnabled: false` in `tauri.conf.json`), which Playlists need on every system, so Tauri's own file-drop events are off; enabling them would stop Songs being dragged onto Playlists. A drop of files is therefore a browser drop (`useWindowDrop`, mounted once in `App.tsx`): while files are dragged over the window an overlay says "Drop to prepare these files for import"; drags of Songs and Playlists carry no files and are left alone; a drop goes to the Import page.

- **macOS:** the paths are read from the system's drag pasteboard (`import_dropped_paths`, `NSPasteboard` with `NSPasteboardNameDrag`), and used only if their names are exactly the dropped items' names, so an old pasteboard is never used. Folders come as folders and are searched by the core.
- **Elsewhere** (and on macOS if the paths don't match), the webview gives no paths: the files' contents are sent (`import_add_contents`, the raw bytes with the name in a header) and staged as copies; folders are read through the browser's directory entries. Such files have no original, so the Trash isn't offered for them.

## Tests

`crates/opentransorma-core/src/import/tests.rs` (generated fixtures only): folders searched, hidden and non-audio files skipped, nothing written to the originals; gaps and format; edits written to the staged copy through the guard, never the original; staging surviving a reopen; Import making Songs (Album derived, reviewed, a rescan finding nothing new); never overwriting a file or a Missing Song's name; Skip, Keep both and Replace (same id, Playlist entry kept, old file in a fake Trash, name taken back), and Replace keeping both when the Trash fails; unplayable and vanished files skipped; contents without a path; a read-only Library refused; the import folder inside the Root Folder; `destination` and `convert_to`; lookup groups and accepting a suggestion. `app/src-tauri/src/import.rs` tests the drop-path check; `app/src/import/Import.test.tsx` the page, the duplicate choice, Import and the Trash offer, the folder choice, read-only, removal, lookup, the staged tag editor, drops with and without paths, the window drop and the Files drop area.

## Not yet verified

- Dropping on the real window on each system (the drag pasteboard on macOS, contents elsewhere), and the Trash on Windows and Linux: checked by hand, not in CI.
- Large drops (hundreds of files) are read before the page fills in; there is no progress bar for staging yet.
