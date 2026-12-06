# Housekeeping Crate

Spec for v1. Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md). Fixes use the editor from [Tag editing](tag-editing.md); items come from [Scanning](scanning.md) and the [Library Database](library-database.md).

## Where it lives

- **Crate tab:** its own tab after Files, with a **count badge**.
- **No interruptions:** no pop-ups and no notifications. It's there when the user goes looking.

## Sections, most urgent first

Each section is collapsible and shows its count.

| # | Section | Items | Fixes |
|---|---|---|---|
| 1 | **Problems** | Failed tag writes; unimportable files (DRM, unsupported, corrupt) | Retry write · Show in Files · Dismiss |
| 2 | **Needs a decision** | Missing Songs; unresolved matches (a file matching several Songs); Recording-link suggestions; imported playlist files changed on disk; playlist entries that matched no Song; Songs the user added by hand | Relink… / swap in another Song of the same Recording / Remove · pick the right match · Accept / Reject link · Re-import / Keep mine · Find… / Remove entry · Edit note… / Done |
| 3 | **New** | Songs seen for the first time since the first scan | Mark reviewed (one, selection, all) · Edit tags |
| 4 | **Tag gaps** | Empty fields on the Library's checklist; Loose tracks; spelling variants; suspicious separators | Edit tags (single or bulk) · Pick the spelling to keep · Split on this / Never split · Dismiss |
| 5 | **Not read yet** | Cloud-only files no device has read | Download & read (shows count and size first) |

### Rules per kind

- **New:**
  - The **first scan** of a Library marks nothing as New.
  - Afterwards, every Song seen for the first time enters New. It leaves on **Mark reviewed** or when its Tags are edited.
  - New items never expire on their own.
- **Tag gaps:** checked against a **per-Library checklist**. The default is Title (when it is only a filename), Artist, Album Artist, Genre, Year and Cover art. Style and other fields can be ticked on.
- **Online suggestions** for Tag gaps (MusicBrainz, Discogs; off until turned on in Settings) are found by [online lookup](metadata-lookup.md) and stored per Song and field. They are shown in **Suggested tags**, after Tag gaps and not counted in the badge (#109, see "As built (UI)").
- **Loose tracks:** a missing **Album** is not an error, because Singles & Loose Tracks is a legitimate home. It shows as a gentle "Loose track: add an Album?" that is easy to dismiss.
- **Spelling variants:**
  - **Matching:** Artist, Album, Genre and Style values that are identical once case, accents, whitespace and `&`/`and` are ignored. Exact matches after folding only; no fuzzy matching in v1.
  - **Fix:** **Pick the spelling to keep** bulk-writes it to every affected Song through the write guard.
- **Recording-link suggestions:** Songs in different Recordings with the same Title and Artists (after folding) and durations within 5 seconds; remixes and edits stay separate. **Accept** links them; **Reject** unlinks them, and an unlink is never suggested again. See `recording_link` in [Library Database](library-database.md).
  - **Remaster labels don't count (#82):** when comparing Titles, a trailing label is ignored if it is written as `(label)`, `[label]` or after a spaced dash (` - label`, also `–` or `—`), and is one of:
    - `Remaster` / `Remastered`, optionally preceded by `Digital`, optionally followed by `Version`, with an optional four-digit year before and/or after: "2011 Remaster", "Remastered 2011", "2009 Digital Remaster", "Remastered Version";
    - `Album Version`.
  - Labels are matched on the folded Title, so case, accents and spacing don't matter. Several trailing labels are all ignored ("Song (Album Version) [Remastered 2011]" matches "Song"), but never the whole Title: "(Remastered)" alone stays as it is. A label must end the Title and be set apart; "Remastered Song" and "Song Remastered" are not changed.
  - Every other label still counts, because it usually names a different recording: Radio Edit, Extended Mix, Live, Remix, Acoustic, Demo, Instrumental, Single Version. "Song (Live) [Remastered]" is suggested with "Song (Live)", not with "Song".
  - The 5-second duration check still applies. This only adds suggestions; grouping by ISRC and the user's links and unlinks are unchanged.
- **Suspicious separators:**
  - **What is flagged:** multi-value fields (Artist, Album Artist, Genre, Style) containing a likely joiner that isn't the field's Separator: ` feat. `, ` ft. `, ` x `, ` / `, `; `, ` & `.
  - **Fixes:** **Split on this** adds the joiner as a Separator for the field or for this Song. **Never split** adds a Split Exception.
  - **Titles are not flagged:** `feat.` in a Title is normal.

## Fixing

- Every item has **inline actions**. Multi-select opens the shared tag editor for bulk fixes.
- A fixed item leaves the Crate **immediately**.
- **Dismiss** ("this is fine") works on any item. Dismissals are stored and only come back if the data behind them changes (e.g. the Song's Tags change). A **Dismissed** filter shows them for review or undo.

## Stored vs. computed

- **Computed on demand** from the Library Database, so they are always accurate: tag gaps, Loose tracks, spelling variants, suspicious separators, Missing Songs, not read yet, Recording-link suggestions.
- **Stored,** because they can't be recomputed:

| Table | Columns |
|---|---|
| `crate_dismissal` | `kind`, `subject` (Song id, value key, etc.), `fingerprint` (hash of the data the item was based on; a mismatch un-dismisses it), `dismissed_at` |
| `song` | `first_seen_at` and `reviewed_at`: a Song is New when `first_seen_at` is later than the Library's first-scan time and `reviewed_at` is empty |
| `write_failure` | `song_id`, `attempted_at`, `fields`, `reason`; `edit` and `cover`, the edit tried, for Retry write |
| `unresolved_match` | `file` (path, size, mtime, file_id), `candidate_song_ids` |
| `playlist_import` | imported playlist files; `changed_at` set means "changed on disk" (Re-import / Keep mine) |
| `playlist_import_unresolved` | entries of an imported playlist file that matched no Song |
| `crate_note` | `song_id`, `note`, `added_at`: Songs the user added by hand (#110) |
| `library_setting` | `crate.gap_checklist`, the checklist of fields that count as gaps |

## As built (backend)

The code is `crates/opentransorma-core/src/housekeeping/`; the app's commands are in `app/src-tauri/src/housekeeping.rs`. Decisions made where the sections above are silent:

- **Queries:** `overview` counts every kind, active and dismissed, per section; the **badge** counts the active items in Problems and Needs a decision only; New, Tag gaps and Not read yet show their counts in their sections, so a big Library's gentler housekeeping doesn't swamp the badge. `items` returns one kind's items a page at a time (`offset`, `limit`, the total, and the Songs the page names). Items are computed per kind and then paged. Measured on 100k synthetic Songs (release build, macOS): `overview` about 0.8 s, any first page at most about 0.25 s.
- **Subjects** (what a dismissal names): the Song id for Song items; the failure's id for a write failure; the file's path for an unresolved match (its row is rewritten by every scan) and for a changed playlist file; both Song ids for a Recording suggestion; field and variant key for a spelling variant; Song, Facet and folded value for a suspicious separator.
- **Fingerprints** are XXH3-128 of what the item is based on: for Song items about Tags (tag gaps, Loose tracks, suspicious separators, Recording suggestions) every Tag of the Song and the columns copied from them; a write failure's time, fields and reason; an unimportable or not-read-yet file's size and modified time; a Missing Song's `last_seen_at`; an unresolved file's size, modified time and candidates; a changed playlist's `changed_at`; a New Song's `first_seen_at`; a spelling variant's set of spellings. Unrelated changes (another Song, a Song joining an existing spelling) leave a dismissal in place.
- **New:** the first scan's time is the `library_setting` `crate.first_scan_at`, written by the first scan in its own transaction. A Library scanned before this existed takes the earliest `first_seen_at` (every Song of a first scan shares it). New means `first_seen_at` after it, `reviewed_at` empty and present. **Mark reviewed** sets `reviewed_at`; the tag editor (#42) marks a Song reviewed whenever it saves its Tags.
- **Tag gaps:** judged only for present Songs whose Tags were read. The checklist is a JSON array of upper-case field names. `TITLE` is a gap when the Title is missing, is the whole file name, or is the file name without extension when that starts with a track number ("01 Track"); a Title that merely matches a file named after it is a real Title. `YEAR` is the Song's year (`DATE` or `YEAR`). `ALBUMARTIST` is only a gap for a Song on an Album that isn't a compilation. Any other field is a gap when it has no non-empty value. **`COVER` finds nothing yet:** the tag cache doesn't record embedded pictures.
- **Spelling variants:** the key is the folded value with `&` read as `and` and every space removed (so `AC / DC` and `AC/DC` match, `AC/DC` and `ACDC` don't). Artist, Album Artist, Genre and Style are checked separately; Albums are compared within the same folded Album Artist, so same-titled Albums by different Artists aren't variants. Spellings are listed most-used first. `variant_songs` gives the Songs **Pick the spelling to keep** writes to; the write is the tag editor's `tag_editor::plan_spelling` (command `crate_pick_spelling`): in each of those Songs, every value of the field whose variant key matches becomes the chosen spelling (a Song's other values are kept, and the file's style of joining is kept), through the write guard. The chosen spelling must itself have the item's variant key.
- **Suspicious separators** are checked on Facet values after splitting, so a joiner that is already a Separator has been split away, and Split Exceptions are never flagged. Joiners are compared ignoring ASCII case. **Split on this** appends the joiner, as spelled in the value, to the field's Separators, or to the Song's own (starting from the Library's). **Never split** adds the whole value as a Split Exception.
- **Missing:** each item lists how many Playlists hold the Song and the copies of its Recording that aren't Missing.
  - **Relink…** takes a file inside the Root Folder that the scan would hold as audio. If the scan already made a new Song of it, that Song is folded into the Missing one: its file, Tags, file IDs, Playlist entries, Plays and write failures move over, and its Recording links, Separator overrides and review state are dropped. The file is then recorded as a scan would (by `lstat`) and its Tags are read again.
  - **Swap in** needs a copy of the same Recording that isn't Missing. Playlist entries keep their positions, Plays move with them (same music), and the Missing Song is removed.
  - **Remove** works on Missing Songs only. Playlists close up; Plays stay in Listening History without a Song, with the names they were played under.
- **Unresolved matches:** **Pick the right match** gives the chosen Song the file's path. The other candidates become Missing unless another unresolved file may still be theirs, and the chosen Song is taken off other files' candidate lists. There is no "none of these"; Dismiss covers it.
- **Recording suggestions:** Accept and Reject are `recordings::link` and `unlink`.
- **Changed playlist files** are offered only while their Playlist exists. **Re-import** replaces the Playlist's entries (and drops its saved hand order) and its unresolved entries. **Keep mine** records the file as it is now as the imported version, so it is flagged only when it changes again; if the file can't be read it just clears the flag. Both are user actions, so they may download a cloud-only playlist file.
- **Write failures** are recorded by the tag editor through `record_write_failure` and cleared by `clear_write_failures` after any successful write of the Song. The row also keeps the edit that was tried (`edit`, a JSON object, and `cover`, the new cover's bytes; added by `migration_tag_editor.sql`), so **Retry write** (`tag_editor::plan_retry`, command `crate_retry_write`) tries the same edit again on top of what the file holds now, without a conflict check. A retry that fails again replaces the failure it retried. Failures recorded before the edit was kept can't be retried ("edit the Tags again instead").
- **Skipped is not failed:** a Missing Song, or a cloud-only one the user didn't agree to download, is reported in the save's summary but doesn't go to the Crate.
- **Not read yet:** present, cloud-only Songs whose Tags are still `pending`. The overview carries their total size. **Download & read** (#111) is `scan::plan_download` / `DownloadJob::read` / `scan::record_download` (see [Scanning: Download & read](scanning.md#download--read)); `not_read_yet_songs` gives the active (not dismissed) ones for "all". A Song read leaves the section because its Tags are `read` now. One that downloads but can't be decoded becomes Unimportable (a Problem), as when a scan finds one; one that couldn't be read (no network, the provider refused, changed meanwhile) stays Not read yet, with the reason in the run's summary only: nothing is stored, since the next try may well work. A read-only Library refuses it.
- **Unmatched playlist entries** (#44): each `playlist_import_unresolved` row is an item (`unmatched_entry`, in Needs a decision), listed under its Playlist (by Playlist name, then file, in file order), only while that Playlist exists. Subject `ord:rel_path`; fingerprint the entry's text. **Find…** (`find_unmatched_entry`) puts the chosen Song into the Playlist where the entry stood in the file: after as many entries as came before it in the file and did match (the file's position less the unmatched entries still before it), at most at the end; the entry is then forgotten. **Remove entry** (`remove_unmatched_entry`) just forgets it; the Playlist is unchanged. A Re-import replaces them as before.
- **Added by hand** (#110): **Add to Housekeeping Crate…** in every Song row menu (Files, Browse, Search, Playlist pages) and on the Song page, for one Song or a selection, asks for an optional note ("wrong year") and stores it in `crate_note` (`migration_crate_notes.sql`). Each Song is an item (`by_hand`, "Added by you", in Needs a decision, so the badge counts it), newest first; subject the Song id, fingerprint the note and when it was added. Adding a Song that is already there brings it back if dismissed and replaces its note only if a new one is given. **Edit note…** (`set_note`), **Done** (`done_by_hand`, deletes the row) and Dismiss. Like Plays, the note follows the Song through Relink and Swap in (if both Songs have one, they are joined with " · "); removing the Song removes it.
- **Read-only Libraries** show the Crate; every action fails with "open read-only" before changing anything.

## As built (UI)

The Crate tab is `app/src/crate/` (#44).

- **Badge:** the active items of Problems and Needs a decision, on the Housekeeping tab, hidden at 0. Unmatched playlist entries count **once per Playlist**, however many entries it has (`overview`'s `badge`); they are still listed one by one. The overview is read in the background (`crate/store.ts`): the badge and the page show the last counts and never wait. It is read again at once on `crate-changed`, and at most once every 5 s while `songs-changed`, `playlists-changed` or `library-status` keep arriving (a scan), one read at a time.
- **Page:** the five sections, each collapsible with its count; Problems and Needs a decision start open, the others closed (remembered per device), so a big Library's gentler housekeeping isn't read until asked for. Inside, each kind with items has its own list, read 50 at a time with Previous / Next, and read again when the Crate changes. A fixed item leaves its list at once.
- **Fixes per kind:** Retry write · Edit tags… · Show in Files · Dismiss (failed writes); Show in Files · Dismiss (unimportable); Relink… (a file chooser opened in the Song's old folder) · Swap in… (a menu of the Recording's other copies) · Remove (asks first) · Dismiss (Missing); This one, per candidate · Dismiss (unresolved matches); Accept link · Reject link (Recording suggestions); Re-import (asks first) · Keep mine · Dismiss (changed playlist files); Find… (searches the Library, starting from the entry's file name) · Remove entry · Dismiss (unmatched entries, under a heading per Playlist); Mark reviewed · Edit tags… · Dismiss and Mark all reviewed (asks first) (New); Edit tags… · Dismiss (empty fields); Add an Album… · Dismiss (Loose tracks); Keep this, per spelling · Dismiss (spelling variants); Done · Edit note… · Edit tags… · Dismiss (added by you, with the note shown); Split on "joiner" (Library), its … menu for this Song only, Never split · Dismiss (suspicious separators). Retry write and Keep this ask before downloading cloud-only files when the first try skipped some.
- **Selection:** Song items have checkboxes (and select-all for the page); the selection's bar offers Edit tags… (the shared editor, for bulk fixes), Mark reviewed (New), Done (added by you), Remove (Missing), Download & read… (Not read yet), Dismiss, or Undismiss in the Dismissed filter.
- **Dismissed filter:** "Needs attention / Dismissed (n)" switches every section to its dismissed items, each with Undismiss.
- **Tag gap checklist:** *Checklist…* in the Tag gaps header: the default fields, Style and a few common ones to tick, and any other field typed in.
- **Not read yet** shows the count and total size and **Download & read all…**; the selection's bar adds **Download & read…** for the chosen Songs (`crate/download.ts`, commands `crate_download_size`, `crate_download_and_read`, `crate_cancel_download`, `crate_download_progress` in `app/src-tauri/src/download.rs`). Both ask first with "*n* files (*size*) will be downloaded from the cloud, one at a time, and their Tags read". While it runs, the section shows "Downloading & reading 3 of 12 · 120 MB of 1.9 GB" with a progress bar and **Cancel** (stops before the next file; the file downloading finishes), and the progress line is still there after leaving the Crate and coming back. Each file is read on a blocking worker, never the Library thread, and recorded on the Library thread as soon as it is read; each Song read is announced with `songs-changed` naming it (and its cover), so it appears in Browse, Search and every open view at once, and `crate-changed`, so it leaves the list. Afterwards a line says what happened ("Read 10 Songs · 1 can't be played (see Problems) · 2 not read: *reason*") until **OK**. One run at a time. Off in a read-only Library.
- **Read-only Library:** the Crate shows, every fix is off and says why (Show in Files and the filter still work).
- **Extra groups:** `crate/groups.ts` is where groups that don't come from `crate_overview` register (title, the section they follow, a count hook and a render function). They show after their section in Needs attention only, with the same collapsible header (closed at first), and aren't counted in the section or the badge.
- **Suggested tags (#109, `crate/Suggestions.tsx`, `suggested.ts`, `suggestionsRead.ts`):** online lookup's suggestions, after Tag gaps; the count is the number of suggestions on offer (`lookup_suggestions(0, 0)`'s total).
  - **Status line** at the top: what lookup is doing, as Settings words it ("Online lookup: Up to date: 40 Songs checked."), Songs asked for with Look up…, and a link to Settings when Discogs refused the token. With lookup off: "Looking up missing Tags and covers online is off. Turn it on in Settings" (a link). Read again on `lookup-status` and `lookup-suggestions-changed`.
  - **Grouped by Album:** Songs next to each other in the list (it is ordered by path) with the same Album title (folded) are one group; a Song on no Album is a group of its own ("On no Album"). The group's header shows the first suggested cover, the Album, and every release its suggestions came from ("From MusicBrainz: Blue (1971) · Discogs: Blue").
  - **Per Song:** its name (a link to the Song page), Artist, cloud badge and path, then a row per field: the field, its current value ("empty"; a cover "none"), the suggestion (several values joined with "; "), its source and release (confidence as the tooltip), **Accept** and **Dismiss**. A cover suggestion shows the image small; a click shows it large in a dialog with its source. An image this device's lookup cache doesn't have says so (accepting leaves it out).
  - **Accept** (a field), **Accept all** (a Song, or an Album with more than one Song) and the matching **Dismiss** / **Dismiss all**. Accepting asks `lookup_accept` for the edits and saves them through the tag editor's save (`tags/saveFlow.ts` `saveEdits`), never another way: the cloud-download question first (*Download and save*, *Skip them*, *Back*), then one `tags_save` per Song, the later ones joined to the first (`continues`) so one **Undo** puts all back; the "Changed on disk" prompt for fields that changed since lookup saw them (answers saved as a follow-up of the same edit); the summary toast with Undo. Write failures go to Problems like any write. A refused save (read-only) is shown above the list.
  - **After accepting:** the save's `songs-changed` updates every view at once, and hides the saved Songs' other suggestions (their file changed). Songs that still had suggestions not accepted are queued with **Look up…** (`lookup_songs`) so those come back, mostly from the cache. Dismissed values never come back.
  - **Read again** on `lookup-suggestions-changed`, `songs-changed` (throttled as every view is) and when a Library opens or closes. 200 suggestions are read at first, **Show more** adds 200; a Song the read may have cut short is left for the next read, so **Accept all** for a Song always means all its suggestions.
  - **Read-only Library:** the suggestions show; Accept and Dismiss are off with the reason.
- **Shared save prompts:** the tag editor's "Download cloud-only files?" and "Changed on disk" prompts are `tags/SavePrompts.tsx`, used by the editor and by `saveEdits`.
