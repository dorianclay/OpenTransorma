# Library Database

Spec for v1. Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md); the layout decision is recorded in [ADR 0002](../adr/0002-library-database-snapshot-layout.md). Background research: `research/db-cloud-sync` and `research/audio-hashing` branches.

## Where it lives

```
<Root Folder>/
  .opentransorma/
    library.db                          # Snapshot: SQLite, journal_mode=DELETE, replaced only by atomic rename
    lock.json                           # lease, replaced only by atomic rename
    events/<device-id>/<yyyy-mm>.jsonl  # Plays, append-only, one writer per file
<app-data>/OpenTransorma/
  libraries.json                        # this device's known Libraries: library_id, Root Folder location, last opened
  libraries/<library_id>/
    working.db (+ -wal, -shm)           # live SQLite in WAL mode: the only database the app ever opens for writing
    local.lock                          # OS-level lock: one app instance per Library per machine
    pending-plays.jsonl                 # Plays waiting while the Root Folder can't be written
    thumbnails/                         # rebuildable artwork thumbnails
  device.json                           # device_id, device settings (output device, EQ/limiter, window, theme override, online lookup, Last.fm, waveform)
  lookup/                               # online lookup's cache of answers (cache.db) and suggested covers (covers/)
  lastfm/                               # Plays waiting to be sent to Last.fm (waiting.db)
  waveforms/                            # rebuildable waveforms of recently played Songs, at most 10 MB
```

- **Opening a Library:** make sure the Snapshot and lock are downloaded locally, then take the local OS lock, then acquire the lease. Load the working copy: reuse the cached one if its `library_id` matches and its generation is at least the Snapshot's, otherwise copy the Snapshot in. Finally, fold any unseen Play events into the working copy.
- **Publishing a Snapshot:**
  1. `VACUUM INTO` a temp file in `.opentransorma/`.
  2. Set `journal_mode=DELETE`, run `quick_check` and fsync.
  3. Re-read the current Snapshot's generation and look for conflicted copies; stop and ask the user if either is unexpected.
  4. Rename the temp file over `library.db`. On Windows, retry with backoff if the rename fails.
- **When to publish:** on close, on suspend or quit, and every ~10 minutes while there are unsaved changes.
- **Lease:** `lock.json` holds `library_id`, `device_id`, `device_name`, `session_id`, `heartbeat_seq`, `heartbeat_at`, `lease_seconds`, `snapshot_generation`.
  - **Heartbeat:** every ~5 minutes.
  - **Staleness:** judged by whether `heartbeat_seq` advances, measured on the local monotonic clock, never by the other device's wall clock.
  - **Another device holds it:** the user chooses **Open read-only**, **Wait** or **Take over**. The app never breaks a lock automatically.
- **Divergence:** if the Snapshot's generation isn't the one expected, or conflicted copies exist, the user picks keep theirs, keep ours, or merge. Plays always merge losslessly from the event files. Everything else is last-writer-wins, chosen by the user.

## What is stored vs. derived

| Kind | Tables | Survives a rebuild from Tags? |
|---|---|---|
| **Stored, stable UUID** | `song`, `playlist`, `playlist_folder`, `playlist_entry`, `play`, `artwork`, `library_setting` | They *are* the record |
| **User decisions** | `recording_link` (link/unlink overrides), `version_link` (versions of a Recording), `split_exception`, `separator_default`, `separator_override` | Stored; applied on top of derivation |
| **Tag cache** | `tag` (every text tag), Facet columns copied onto `song` | Rebuildable by rescanning the files |
| **Derived** | `artist`, `album`, `genre`, `style`, `song_facet`, `recording` (automatic groups), FTS5 index | Rebuildable at any time; nothing in them is truth |

## Schema sketch

Types and indexes are indicative only; the build issues will finalise them.

The schema as built is [`schema_v1.sql`](../../crates/opentransorma-core/src/library/schema_v1.sql). Two conventions it settles:

- **Keys:** stored records (Songs, Playlists, Playlist folders, Plays, artwork) are keyed by a UUID stored as a 16-byte BLOB, and other tables reference that same UUID. Every device sees the same ids, so diverged copies merge without translating references. New ids are UUID v7 (time-ordered). Measured on 50,000 Songs with 20 tags each, this costs about 35% more than integer keys (47 MB vs 35 MB), which is small next to a music library; UUIDs as text would nearly double it.
- **Times:** Unix milliseconds, UTC.

- **`meta`**: `library_id`, `generation`, `parent_generation`, `writer_device_id`, `written_at`, `schema_version` (mirrors `PRAGMA user_version`).
- **`root_folder`**: `id`, `label`. v1 allows exactly one row, but the table exists so more Root Folders can be added later without a migration.
- **`song`**: `id` (UUID), `root_folder_id`, `rel_path` (forward slashes, as stored on disk), and `status`, one of:
  - `present`
  - `missing`: never deleted automatically; the Housekeeping Crate relinks or removes it
  - `unresolved`: parked by a rescan
  - `unimportable`

  Identity signals: `size`, `mtime`, `audio_key` (XXH3-128 of interior audio slices), `audio_key_version`, `is_cloud_only`, `tags_state` (`read` | `pending` | `stale`), `first_seen_at`, `last_seen_at`, `reviewed_at`. Audio properties: `codec`, `sample_rate`, `bit_depth`, `channels`, `duration_ms`, `id3_version`. Loudness: `loudness_lufs` (integrated, in LUFS) and `true_peak` (in dBTP), measured with EBU R128 when the file has no ReplayGain tags and never written to the file (see [Queue and playback](queue-and-playback.md)). Copied Facet fields: `title`, `album`, `album_artist`, `year`, `track_no`, `disc_no`, `is_compilation`, `isrc`. Derived: `album_key` (the Song's Album, or none), `isrc_key` and `recording_id` (see `recording`).
- **`song_file_id`**: `song_id`, `device_id`, `file_id`. File IDs differ between devices, so each device records its own (see [Scanning](scanning.md)).
- **`tag`**: `song_id`, `field` (normalised key, e.g. `ARTIST`, `STYLE`, `GROUPING`, `CATALOGNUMBER`), `ord`, `value`, `native_multi`. Holds every *text* tag. Binary payloads are never cached: DJ Data, embedded pictures, GEOB, unknown binary frames.
- **`separator_default`**: `field`, `separator`, `ord`. These are per-Library, per-field defaults. A new Library starts with `ARTIST` and `ALBUMARTIST` → `, `, `, & `, ` & `, `\\`; `GENRE` and `STYLE` → ` / `, `; `, `\\`. A field with none splits on `\\` only. The longest matching Separator wins, and `ord` 0 is the one used to join values when writing.
- **`separator_override`**: `song_id`, `field`, `separator`. When a Song has any for a field, they replace the Library's for that field.
- **`split_exception`**: `field`, `value` (e.g. `ARTIST` / `Tyler, The Creator`). Compared folded, and kept whole in every multi-value field.
- **`song_facet`** (derived): `song_id`, `facet` (`artist` | `album_artist` | `genre` | `style`), `value_key` (folded), `value` (display), `ord`. Which Tag field feeds each Facet is the `library_setting` `facet_field.<facet>` (default `ARTIST`, `ALBUMARTIST`, `GENRE`, `STYLE`). Folding ignores case, accents and repeated whitespace (see `fold.rs`).
- **`album`** (derived): `key` = folded Album Artist + folded Album title. Compilations use Album Artist "Various Artists". A Song with no Album Artist uses its first Artist. Songs with no Album tag belong to no Album; each Artist's page shows them as **Singles & Loose Tracks**.
- **`recording`** (derived): `id`. Each Song gets a `recording_id`, grouped automatically by ISRC and then adjusted by `recording_link`. As built (`recordings/`):
  - **ISRC key:** `song.isrc_key` (derived) is the ISRC in upper case without hyphens or spaces, or empty unless it is well-formed (two letters, three letters or digits, seven digits), so placeholders such as `0` or `000000000000` group nothing.
  - **Order:** links are applied first, oldest first; then Songs sharing an ISRC key are joined, in Song id order. A join that would put two unlinked Songs in one Recording is refused, so an **unlink always wins**. Of three copies sharing an ISRC where the user unlinked the first two, the third joins the first.
  - **Ids** are kept where they can be: a regrouped Recording keeps the smallest id its Songs had, so Songs whose grouping didn't change keep their `recording_id`. Missing Songs keep their Recording, so the Housekeeping Crate can offer another Song of it.
  - **When:** for each batch of Songs whose Tags were read, regrouping only those Songs and the Songs reachable from them through their old Recordings, ISRCs and links; after each decision; and for the whole Library on demand and when the migration that added `isrc_key` runs.
- **`recording_link`**: `song_id`, `other_song_id`, `kind` (`link` | `unlink`), `decided_at`. One row per pair, the smaller Song id first. Title and artist matches are only *suggestions* until the user confirms them in the Housekeeping Crate.
  - **Accept** stores `link` and removes the unlinks that kept the two Recordings apart (the latest decision wins). **Reject** stores `unlink`, which also stops the suggestion coming back; no `crate_dismissal` is needed. A decision can be forgotten, making grouping automatic again.
  - **Undo** (#128): `link` and `unlink` return the rows they removed (the pair's earlier decision; for a link, the unlinks that kept the two Recordings apart). `undo` deletes the pair's decision and reinserts those rows with their original `decided_at`, skipping rows whose Songs are gone, then regroups; since links apply oldest first, the grouping is what it was (Recording ids may differ). For a Crate suggestion nothing was removed, so undo is `forget`.
  - **Suggestions:** two Songs in different Recordings whose folded Titles are equal, whose sets of folded Artists are equal, and whose durations are within 5 seconds (when both are known). One suggestion per pair of Recordings. Remixes and edits stay separate: their Titles differ ("(Extended Mix)", "(Radio Edit)"), or, tagged with the same Title, their durations do. Exact matches after folding, except that trailing remaster, "Album Version" and "Original Mix" labels are ignored (the rule is in [Housekeeping Crate](housekeeping-crate.md), Recording-link suggestions); no fuzzy matching.
- **`version_link`** (#129, `migration_versions.sql`; code in `versions/`): `song_id`, `other_song_id`, `kind` (`link` | `unlink`), `decided_at`. One row per pair, the smaller Song id first, like `recording_link`. A `link` marks one Song as another **Version** (remix, edit, extended mix, live, acoustic, instrumental…) of the other's Recording. It **never merges Recordings**: grouping, Plays and Swap in don't read this table, and a version is never swapped in for a Missing Song.
  - **Read through Recordings:** Recording ids are derived, so rows name Songs and are resolved through the Songs' current Recordings: a link between any Song of one Recording and any Song of another links the two Recordings. A Song's **other versions** are every Song of the Recordings reachable from its own through links, both ways and transitively (two remixes linked to one original list each other). Each knows whether it is linked to the Song's Recording directly.
  - **Decisions:** Accept (Crate) and Link a version… (Song page) store `link` and remove the `unlink`s between the two Recordings; Reject (Crate) and Unlink (Song page) store `unlink` and remove the `link`s between them: the latest decision wins. Linking two copies of one Recording is refused. Each returns the rows it removed; **Undo** deletes the pair's row and puts those back with their `decided_at`, skipping Songs that are gone.
  - **Follows the Song:** Relink and Swap in move a Song's rows to the Song that stays (a row that Song already has about the same Song wins; a row about itself is dropped); removing a Song removes its rows (`ON DELETE CASCADE`). A new Song with any row is never folded into a Missing Song by audio key.
  - **Suggestions** are computed on demand (see [Housekeeping Crate](housekeeping-crate.md), Version-link suggestions); `unlink` rows stop them, so no `crate_dismissal` is needed.
- **`playlist_folder`**: `id`, `parent_id`, `name`, `ord`.
- **`playlist`**: `id`, `folder_id`, `name`, `ord`, `source` (`user` | `imported:<rel_path>`), `kind` (`manual`; `smart` later, with `rules`), `previous_order` (the hand order saved by *Apply this order*). See [Playlists](playlists.md).
- **`playlist_entry`**: `playlist_id`, `ord`, `song_id`. Entries point at the **Song**, not the Recording. If a Song goes Missing and its Recording exists as another Song, the Housekeeping Crate offers to swap it in; it never swaps silently.
- **`play`**: `id` (UUID), `song_id`, `started_at` (UTC), `tz_offset_min`, `played_ms`, `duration_ms`, `device_id`, `artist`, `artists`, `title`, `album`, `album_artist`. The names are a copy taken at play time, so scrobbling works after tag edits or deletion. `artist` is the Artist tag's values joined into one text; `artists` is the Artists one by one, in order, as the Library split them at play time (Separators and Split Exceptions; a JSON array in both places). Plays recorded before `artists` was added have none, and are left alone. Play counts and last-played are derived from this table. The same rows are appended to the device's event file first; the database is the folded view.
- **`play_event_file`**: `file` (`<device-id>/<yyyy-mm>.jsonl`), `folded_bytes`: how far each event file has been folded, always just after a complete line. Event files are named by the month of the Play's start in UTC; a trailing line without its newline is left for the next fold.
- **`artwork`**: `id`, `album_key`, `root_folder_id`, `rel_path`, `kind` (`cover` | `back` | `leaflet` | `disc` | `other`), `ord`, `media_type` (`image/*` | `application/pdf`, so scanned booklets fit later; hook H2 in [Post-v1 fit check](post-v1-fit.md)). Embedded covers are read from the files and are not rows. v1 ships the table; the extended-artwork UI is later work.
- **`library_setting`**: `key`, `value`, for per-Library settings such as which tag field feeds which Facet. Per-device settings live in `device.json`, never here.
- **`playlist_import`**: `root_folder_id`, `rel_path` (the playlist file), `playlist_id` (null once that Playlist is deleted), fingerprint `size`, `mtime`, `content_hash` (SHA-256), `imported_at`, `changed_at` (set when the file changed on disk). **`playlist_import_unresolved`**: `import_id`, `ord`, `entry`. See [Scanning](scanning.md#playlist-import).
- **Housekeeping Crate** tables: `crate_dismissal`, `write_failure`, `unresolved_match`, `crate_note` (Songs added by hand, with a note). See [Housekeeping Crate](housekeeping-crate.md).
- **Online lookup** tables: `lookup_song`, `lookup_suggestion`, `lookup_dismissal`. Its cache and the Discogs token are per device, never here. See [Looking up missing Tags and covers online](metadata-lookup.md).
- **FTS5** (derived): `song_search`, one contentless table over folded title, artists, album, genres, styles, weighted with bm25 (title > artist > album > genre/style), with `search_doc` mapping its documents to Songs and `song_search_vocab` for "did you mean". Paths are excluded; the Files view filters paths itself. See [Search](search.md).

## Versioning

- **Version number:** `PRAGMA user_version`, advanced by forward-only migrations that run on the working copy.
- **Newer Snapshot:** an older app that finds a Snapshot with a newer version opens the Library **read-only** and asks the user to update.
- **Format bumps:** derived tables can be dropped and rebuilt instead of migrated. Changing the Play event format means bumping a `v` field in each JSONL line. Adding an **optional** field, such as `artists`, doesn't: an older app stops folding at a newer `v`, but skips a field it doesn't know.
