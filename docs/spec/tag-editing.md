# Tag editing

Spec for v1. Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md). The tag library choice (lofty, pinned, with TagLib through FFI as the fallback) is in [ADR 0001](../adr/0001-rust-core-tauri-react.md). Background research is on the `research/tag-libraries` branch.

## What can be edited

- **Common fields:** Title, Artist, Album, Album Artist, Genre, Style, Year/Date, Track no./total, Disc no./total, Compilation, Composer, Comment, BPM, Key, Label/Publisher, ISRC, Grouping.
- **Extended fields:** add, rename or remove any custom *text* field (e.g. `CATALOGNUMBER`), in the style of Mp3tag's extended tags view.
- **Cover art:** replace or remove the embedded front cover. Other embedded pictures are kept as they are.
- **Never shown and never editable:**
  - **DJ Data**:
    - ID3 `GEOB` frames whose description starts with `Serato`, plus same-name non-Serato GEOBs (e.g. Mixed In Key's)
    - `RVA2` `SeratoGain`
    - MP4 `----:com.serato.dj:*` atoms (base64 *text*, so they are also excluded from the [tag cache](library-database.md))
    - `SERATO_*` / `serato_*` Vorbis keys
  - **Other binary frames.**
  - **Technical fields:** `iTunSMPB`, `iTunNORM`, encoder, gapless info.
  - **Lyrics:** kept intact when other fields are written; editing them is not in v1.

## Where editing happens

- **Song:** *Edit tags* on the Song page.
- **Many Songs:** multi-select in any list (Album, Playlist, Facet, folder, search, Housekeeping Crate) opens the same editor.
  - A field whose values differ across the selection shows `‹keep›` and is left untouched unless the user types over it.
  - Multi-value fields offer **add value to all** and **remove value from all**.
- **Album:** *Edit album* edits the fields shared by the whole Album (Album title, Album Artist, Year, Genre, Style, Compilation, Disc total, cover art) once, and saves them to every Song on the Album. Renaming an Album or its Album Artist changes which Album the Songs belong to. That is expected, because Albums are derived from Tags.
- **Housekeeping Crate:** uses this same editor (see [Housekeeping Crate](https://github.com/dorianclay/OpenTransorma/issues/14)).

## Multi-value fields

- **In the editor:** each value is shown as a chip, e.g. `Charli xcx` `Billie Eilish`.
- **Saving a field that already had values:** keep the file's existing style. A native multi-value field stays native. A value joined with a Separator is re-joined with that Separator (the Song's override, else the Library default for the field).
- **Saving a field that had no value:** write **one string joined with the Library's Separator for that field**, not native multi-value. Apple Music, Serato and Windows Explorer show only the first native value.
- **Fixing splits from the editor:**
  - **Never split this value** adds a Split Exception for the whole Library.
  - **Separator for this Song…** sets a per-Song override.

## Saving

1. **Field-level patch.** Re-read the file's current Tags, then apply *only the fields the user changed* on top of them. Mp3tag or Serato may have rewritten the file since it was cached. If a field the user edited also changed on disk since it was cached, show both values and ask which wins.
2. **Write guard**, per file:
   1. Write to a temporary copy, using lofty's format-specific types.
   2. Keep the ID3 version that was read. MP3s with **no** ID3v2 tag get **ID3v2.3**.
   3. Re-read the copy and verify that the **DJ Data fingerprint** (frame ID, description, MIME type, SHA-256 of each protected item) and the **audio key** are unchanged.
   4. Swap the copy in atomically.
   5. If anything differs, roll back and report the failure.
3. **Bulk and Album edits** commit **file by file** and end with a summary ("498 saved · 2 failed: *reason*"). Failed files go to the Housekeeping Crate.
4. **Undo** reverts the last edit, whether it was one Song, a bulk edit or an Album edit, by writing the previous values back through the same guard.
5. **Cloud-only files:** an edit downloads, rewrites and re-uploads the file. Before any edit that touches cloud-only files, confirm with "312 files (1.9 GB) will be downloaded and re-uploaded".
6. **After a successful write,** update the tag cache and the derived Facets, Albums, Recordings and search index for those Songs straight away, without waiting for a rescan.

## Not in v1

- Renaming or moving files and folders from their Tags (e.g. `Artist/Album/01 Title.mp3`). It belongs with the post-v1 file-moving work.
- Editing lyrics; writing ReplayGain tags (see [Queue and playback](queue-and-playback.md)).
