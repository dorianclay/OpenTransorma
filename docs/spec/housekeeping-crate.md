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
| 2 | **Needs a decision** | Missing Songs; unresolved matches (a file matching several Songs); Recording-link suggestions; imported playlist files changed on disk | Relink… / swap in another Song of the same Recording / Remove · pick the right match · Accept / Reject link · Re-import / Keep mine |
| 3 | **New** | Songs seen for the first time since the first scan | Mark reviewed (one, selection, all) · Edit tags |
| 4 | **Tag gaps** | Empty fields on the Library's checklist; Loose tracks; spelling variants; suspicious separators | Edit tags (single or bulk) · Pick the spelling to keep · Split on this / Never split · Dismiss |
| 5 | **Not read yet** | Cloud-only files no device has read | Download & read (shows count and size first) |

### Rules per kind

- **New:**
  - The **first scan** of a Library marks nothing as New.
  - Afterwards, every Song seen for the first time enters New. It leaves on **Mark reviewed** or when its Tags are edited.
  - New items never expire on their own.
- **Tag gaps:** checked against a **per-Library checklist**. The default is Title (when it is only a filename), Artist, Album Artist, Genre, Year and Cover art. Style and other fields can be ticked on.
- **Loose tracks:** a missing **Album** is not an error, because Singles & Loose Tracks is a legitimate home. It shows as a gentle "Loose track: add an Album?" that is easy to dismiss.
- **Spelling variants:**
  - **Matching:** Artist, Album, Genre and Style values that are identical once case, accents, whitespace and `&`/`and` are ignored. Exact matches after folding only; no fuzzy matching in v1.
  - **Fix:** **Pick the spelling to keep** bulk-writes it to every affected Song through the write guard.
- **Recording-link suggestions:** Songs in different Recordings with the same Title and Artists (after folding) and durations within 5 seconds; remixes and edits stay separate. **Accept** links them; **Reject** unlinks them, and an unlink is never suggested again. See `recording_link` in [Library Database](library-database.md).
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
| `write_failure` | `song_id`, `attempted_at`, `fields`, `reason` |
| `unresolved_match` | `file` (path, size, mtime, file_id), `candidate_song_ids` |
| `playlist_import` | imported playlist files; `changed_at` set means "changed on disk" (Re-import / Keep mine) |
| `playlist_import_unresolved` | entries of an imported playlist file that matched no Song |
| `library_setting` | `crate.gap_checklist`, the checklist of fields that count as gaps |
