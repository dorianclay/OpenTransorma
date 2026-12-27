# Tag editing

Spec for v1. Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md). The tag library choice (lofty, pinned, with TagLib through FFI as the fallback) is in [ADR 0001](../adr/0001-rust-core-tauri-react.md). Background research is on the `research/tag-libraries` branch.

## What can be edited

- **Common fields:** Title, Artist, Album, Album artist, Genre, Style, Year/date, Track no./total, Disc no./total, Compilation, Composer, Comment, BPM, Key, Label/publisher, ISRC, Grouping.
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
  - **Separator for this song…** sets a per-Song override.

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

### Write guard details

Decisions made while building the guard (#41), where the steps above are silent. The code is `crates/opentransorma-core/src/tags/write/`.

- **The DJ Data fingerprint** is read by the core's own small parser, not by lofty, so a lofty bug can't hide itself (lofty merges fully identical ID3 frames as it reads). It is the ordered list of DJ Data items: ID3 `GEOB` frames whose description starts with `Serato` (any MIME type, so Mixed In Key's same-name GEOBs count), `RVA2` `SeratoGain`, `TXXX` frames named `SERATO_*`, MP4 `----:com.serato.dj:*` atoms and `SERATO_*`/`serato_*` Vorbis keys (case kept). An ID3 item's bytes are its frame body with unsynchronisation removed. A compressed or encrypted `GEOB`/`RVA2`/`TXXX` counts as DJ Data and is compared by its raw bytes. **Order counts**: Serato reads the first of two same-name GEOBs.
- **The guard also checks**, besides the fingerprint and the audio key: the ID3 version is unchanged; every field the edit didn't touch reads back the same; every field it touched reads back as written. Any difference rolls back.
- **Where Tags are written:** MP3 and AAC → ID3v2; WAV and AIFF → the ID3 chunk (a WAV keeps its chunk's case, `id3 ` or `ID3 `); RIFF INFO and AIFF text chunks are left alone. FLAC → Vorbis Comments; Ogg Vorbis, Opus, Speex → their Vorbis Comments; m4a → `ilst`. Other formats (APE, WavPack, Musepack…) can't be edited in v1.
- **New tags:** a file with no ID3v2 tag gets an **ID3v2.3** tag (MP3, WAV and AIFF). An ID3v2.2 tag, which lofty can't write, is rewritten as ID3v2.3. If the file had another tag the reader was showing (ID3v1, APE, RIFF INFO, AIFF text chunks; a FLAC's ID3v2 tag), the new tag starts with its fields, so nothing disappears from view; the old tag is left in the file.
- **Multi-values** are written natively: `\0`-separated ID3 frames (also in v2.3, as Mp3tag does), repeated Vorbis Comments, several MP4 `data` atoms. Joining with a Separator (see *Multi-value fields*) is decided by the editor, which then sends one value.
- **Field names** are the normalised names the reader reports (`TITLE`, `ALBUMARTIST`, `CATALOGNUMBER`). An existing field keeps its item (frame ID or `TXXX` description, MP4 atom, Vorbis key spelling and position). A new field goes into the item lofty maps it to, if that reads back under the same name; otherwise a custom item (`TXXX:NAME`, `----:com.apple.iTunes:NAME`, Vorbis `NAME`).
- **Refused edits:** DJ Data keys, `iTunSMPB`, `iTunNORM`, `iTunPGAP`, encoder fields, lyrics, `REPLAYGAIN_*`, pictures stored as text, lower-case or invalid field names. An ID3 track or disc *total* without a number. A date that isn't `YYYY[-MM[-DD]]` in an ID3 date frame.
- **Cover art:** only pictures of type *front cover* are replaced or removed. MP4 pictures have no type; the first `covr` image is the front cover.
- **Conflicts:** the editor passes the values it showed for each edited field. If the file now holds different ones, nothing is written and both are returned, for the "which wins" question.
- **The swap:** the copy is a hidden file (`.opentransorma-save-*.tmp`) in the same folder, made with the OS file copy, so permissions and extended attributes (Finder tags; Windows attributes and alternate streams) carry over. The modification time becomes the time of the write; nothing else about the file's times is kept. The swap is a rename, and is skipped (nothing replaced) if the original's size or modification time changed during the save. A symbolic link is followed: the file it points at is written and the link stays a link.
- **Cloud-only files:** making the copy reads the whole file, which downloads it. Counting and confirming before a bulk edit is the editor's job (#42); on a thread that forbids downloads the write fails as cloud-only and touches nothing.
- **ID3v2.4-only frames in an ID3v2.3 tag are kept** (#81). iTunes and Mp3tag put sort frames (`TSOP`, `TSOA`, `TSOT`) and `TMOO` in v2.3 tags, and Serato writes `RVA2 SeratoGain` there, but lofty drops a fixed list of v2.4-only frames (`ASPI EQU2 RVA2 SEEK SIGN TDEN TDRL TDTG TMOO TPRO TSOA TSOP TSOT TSST`) whenever it writes v2.3, with no option to keep them. So each such frame goes to lofty under a placeholder ID (`TZ00`, `TZ01`…; IDs the tag already uses are skipped) and the real ID and flags are written back over the placeholder's afterwards: same length, so the tag size, padding and WAV/AIFF chunk sizes stay right. A frame the edit doesn't touch is written from its original bytes, read by the core's own parser, so it stays byte-identical (flags included). One the edit writes (`ARTISTSORT` → `TSOP`, `MOOD` → `TMOO`) is encoded by lofty for v2.3 (UTF-16), as are those an ID3v2.2 tag had (`TSP` → `TSOP`) when it becomes v2.3. The code is `write/keep_v24.rs`; the guard still checks the result, so a frame this misses makes the save refused, not lost.
- **lofty is pinned** (`=0.25.5`). An upgrade is a PR of its own; the DJ Data round-trip suite (`crates/opentransorma-core/tests/dj_data_round_trip.rs`) runs in CI on all three OSes and must pass. On an upgrade, check whether lofty can keep v2.4-only frames in v2.3 itself (then `keep_v24.rs` goes) and that its discard list still matches `V24_ONLY`.

**Known limits** (the guard refuses these files, so they go to the Housekeeping Crate instead of losing data):

- lofty merges two *fully identical* ID3 frames into one, so a file with an exact duplicate GEOB can't be edited.
- An MP3 whose Tags were read leniently because lofty refuses the file (a malformed ID3v2 frame, a wrong APE tag size; see [Scanning: Unimportable files](scanning.md#unimportable-files)) is read-only: the guard refuses it before anything is copied (`WriteError::ReadOnly`, "this file's tags are partly damaged, so OpenTransorma only reads them and won't write to the file…", with lofty's message), since lofty can't read it back and rewriting the tag would drop the frames it couldn't parse. The refusal goes to the Crate as a write failure like any other.

### Round-trip suite

Synthetic fixtures only (generated tones; Serato item names with made-up payloads): MP3 ID3v2.4 and v2.3 (Serato GEOBs, a Mixed In Key same-name GEOB, `RVA2 SeratoGain` (in v2.3 between two GEOBs), `TXXX:SERATO_*`, the sort frames `TSOP`/`TSOA`/`TSOT` and `TMOO` in both versions, a cover, an unsynchronised tag, no padding, no tag), WAV (`id3 ` and `ID3 ` chunks, an odd-sized junk chunk), AIFF (v2.3 and v2.4), m4a AAC and ALAC (`----:com.serato.dj` text atoms wrapped at 72 characters and a binary one), FLAC (`SERATO_*`), Ogg Vorbis and Opus (`serato_*`). Each goes through a no-op save, a title edit, multi-value fields, a removal, a sort field and a mood edit, a custom field, track numbers, cover replacement and removal, and all at once; DJ Data and audio must be byte-identical afterwards, and a second identical save must not change the file. Separate tests check that a title edit leaves every other frame of a v2.3 tag byte-identical (MP3, WAV, AIFF; including `TSST` with its read-only flag, `TPRO`, an unknown `XSOP` and a frame named `TZ00`), that sort fields can be edited and added in v2.3, and that an ID3v2.2 tag's `TSP`/`TSA`/`TST` survive its rewrite as v2.3. Real Serato-analysed files are not in the public repo.

**Manual check (one-off, per format).** Analyse a track in Serato DJ, set cues, loops and a beatgrid, edit its title with OpenTransorma, then reload it in Serato and confirm cues, loops, beatgrid and overview are still there. Record the result here.

| Format | Serato version | Date | Result |
|---|---|---|---|
| mp3 (ID3v2.3) | | | not yet checked |
| mp3 (ID3v2.4) | | | not yet checked |
| m4a | | | not yet checked |
| flac | | | not yet checked |
| ogg | | | not yet checked |
| wav | | | not yet checked |
| aiff | | | not yet checked |

### Editor as built (#42)

The core is `crates/opentransorma-core/src/tag_editor/` (tests in `tag_editor/tests.rs`), the commands `app/src-tauri/src/tag_editor.rs`, the UI `app/src/tags/` (tests in `TagEditor.test.tsx`). Decisions made where the sections above are silent:

- **Opening it:** *Edit tags* on the Song page; *Edit tags…* in the Song menu, wherever a Song is shown, for one Song or the selection; *Edit album* on the Album page and *Edit album…* in an Album's [menu](browse.md#right-click-menus). In the Housekeeping Crate, *Edit tags…* on an item or a selection, plus its **Retry write** and **Pick the spelling to keep** (commands `crate_retry_write`, `crate_pick_spelling`), which ask before downloading cloud-only files as the editor does.
- **Fields shown:** the common fields always (even empty), then every other field any selected Song has that the guard may write, by name. DJ Data, technical fields, lyrics, ReplayGain and invalid names are never shown (`tags::write::is_editable_field`, the guard's own list). The common fields are `TITLE ARTIST ALBUM ALBUMARTIST GENRE STYLE DATE TRACKNUMBER TRACKTOTAL DISCNUMBER DISCTOTAL COMPILATION COMPOSER COMMENT BPM INITIALKEY PUBLISHER ISRC GROUPING`. A file that holds one under another name shows it as the common field and keeps its name when written: `YEAR` (ID3v1, RIFF) as `DATE`, `TBPM`/`TMPO` as `BPM`, `KEY` as `INITIALKEY`, `LABEL` as `PUBLISHER`. A new BPM in an ID3 tag goes into `TBPM` (the guard writes a field named `TBPM` to that frame), elsewhere `BPM`. An ID3 `TRCK`/`TPOS` ("3/12") shows as its number, and its total as the total.
- **Edit album** shows Album, Album artist, Year/date, Genre, Style, Compilation, Disc total and the cover, and saves them to every Song of the Album. If the save renames the Album or its Album Artist, the Album page follows its Songs to the new Album.
- **Multi-value fields** (chips) are the fields that feed a Facet (per the Library's Facet fields) and any field a selected file holds natively as several values. Chips are split as Facets are. Other fields are single text inputs; Compilation is Yes/No (`1` or removed).
- **Joining chips** (*Multi-value fields* above): several native values stay native; one value that the Song's Separators split is re-joined with the Separator that first occurs in it; one value they don't split is joined with the Song's own first Separator, else the Library's; no value gets the Library's first Separator. Fields that feed no Facet are only ever native.
- **Field-level patch:** only changed fields are sent: *set* (new values), *add*/*remove* a chip (compared folded), *rename* a custom field. *Set* expects what the editor showed (`raw`, the file's values as cached); a field that showed `‹keep›` expects each Song's tag cache at save time. *Add*, *remove* and *rename* are applied to what the file holds when it is written, so they never conflict. A field already holding the new value is left alone.
- **Conflicts:** a file with any conflicting field isn't written at all until the user answers; the answer (*Mine* or *The file's*, per Song and field) is sent with a second save of only those Songs. *The file's* leaves that field alone and writes the rest.
- **Missing and unresolved Songs are never written** ("Missing: its file can no longer be found"); they are listed as skipped in the summary, not sent to the Crate. **Cloud-only:** the editor counts the selection's cloud-only files and their size and asks "*n* files (*size*) will be downloaded and re-uploaded" with *Download and save*, *Skip them* or *Back*. Skipped, they are reported "Cloud-only: it wasn't downloaded, so it wasn't written". A file is treated as cloud-only if the scan last saw it so or `lstat` says so now, and without the go-ahead the write runs with downloads forbidden, so a file that went cloud-only meanwhile is skipped too. With the go-ahead the write runs on a thread marked as allowed to download (`allow_downloads_on_this_thread`), as the Crate's Download & read does.
- **Where the writes run:** a save is planned on the Library thread, each file is written on a worker thread (never the UI or Library thread) and recorded on the Library thread right after, so the Library stays usable and a bulk save reports progress (`tag-save-progress`) file by file. A read-only Library refuses before anything is written.
- **After a write** (`scan::record_written`), in one transaction: the file's new size and modified time (so the watcher and the next scan see nothing to re-read), audio properties, `song` columns and tag cache, then `facets::derive_songs` (Facets, Albums, search index) and `recordings::regroup_songs`. Then the Song's write failures are cleared and it is marked reviewed. `songs-changed` and `crate-changed` follow; after a save, Undo, **Retry write** or **Pick the spelling to keep**, `songs-changed` names the Songs written and those whose front cover changed (`{ songs, covers }`; other senders, such as a scan, send nothing: anything may have changed).
- **Showing edits everywhere at once** (#96): every view reads again as soon as `songs-changed` arrives, then at most once a second while more keep coming (a scan sends one per batch), with one last read after them (`app/src/songsChanged.ts`): Song tables (Files, Browse lists, Playlists), Browse grids and pages, Search results, the now-playing panel (its row, details and artwork) and the Queue. Before, views waited a second after each event, and the now-playing panel didn't listen at all. Artwork has a version per Song, bumped for each cover the event names (`forgetArtwork`, listened for at the app's top): tiles, page headers, the Song page and the now-playing panel showing it read it again at once, keeping the old picture until the new one arrives; a read begun before the change isn't kept.
- **Failures** go to the Crate with the edit that was tried (see [Housekeeping Crate](housekeeping-crate.md#as-built-backend)), the fields as the editor names them, plus `COVER` when the cover was edited.
- **Summary:** "498 saved · 2 failed: *reason*" (the reason is shown when all failures share it), plus "already up to date", "skipped" and "changed on disk, not saved" counts; in the toast, with **Undo**.
- **Undo** is one level, kept in memory for the app session: the previous values of every field each saved Song's edit touched, and its previous front cover (or none). It is written through the guard and expects the values the edit wrote, so a field changed since is left alone and reported. Answering a conflict joins the follow-up save to the same Undo. Undoing an Undo isn't offered.
- **Never split this value…** asks which value to keep whole (pre-filled with the field's value, to trim down to the name) and adds it as a Split Exception. **Separator for this song…** edits the Song's own Separators for the field, one per line (spaces count), or goes back to the Library's. Both are for one Song and re-read the editor.
- **Completions** (#94, `tag_editor/completions.rs`, `app/src/tags/Completions.tsx`): typing in a field that has Library values suggests them in a list under the input, for single-value fields and for each chip. The values: a field feeding a Facet completes from that Facet (one Artist, Genre… per suggestion, not a joined credit), `ALBUM` from the Albums' titles, and Artist, Album Artist, Genre, Style (when they feed no Facet), Composer, Lyricist, Conductor, Remixer, Arranger, Producer, Original Artist, Label/Publisher (`PUBLISHER` or `LABEL`), Grouping and Mood from the tag cache. Other fields (Title, numbers, dates, Comment, custom fields) have none. Matching folds case and accents (the shared fold): values starting with the text first, then values with a later word starting with it, each by how many Songs use them; shown in the Library's spelling (the most used, ties to the smallest), never the value exactly as typed, nor a chip already there. Up to 8. **Keys:** Up/Down choose, Enter takes the chosen one (with none chosen, Enter does what it did before: adds the chip or saves), Tab takes the chosen one or else the first, Escape closes the list (not the editor). The request waits for an 80 ms pause in typing and is skipped on the Library thread if a newer one overtook it, like search. Each field's values are listed once and kept in memory until the Library changes (any write on its connection); the editor asks with nothing typed when a field gets the focus, so they are ready before the first keystroke. Listing reads only an index (the tag cache's fields through the partial index `tag_completion`): on a 100k-Song Library 10–30 ms, each keystroke after that under 1 ms (`completes_100k_songs_within_a_keystroke`, run by hand).
- **Cover art:** *Replace…* picks an image file, which the app reads; *Remove* removes the front cover. **Pasting** (#95, `app/src/tags/paste.ts`) anywhere in the editor sets the front cover the same way: image data on the clipboard (sent as base64, previewed in the editor) or a copied image file (its `file://` URL, by extension). A paste into a text field that brings text stays a text paste, so an image copied from a web page (which brings its address too) pastes the address into a focused field; with no text on the clipboard, an image pasted while a field has the focus is still the cover. Either way the cover is checked once before any file is written (`tags::write::check_cover`, which the write guard repeats): a JPEG, PNG, GIF, BMP or TIFF image of at most 16 MB; a pasted image of another type or size is refused in the editor before it is sent. Artwork already on screen is read again after a cover change (see *Showing edits everywhere at once*).

**Checks.** Every rule above and in *What can be edited*, *Where editing happens*, *Multi-value fields* and *Saving* has an automated test in `tag_editor/tests.rs`, `TagEditor.test.tsx`, the write guard's tests or the DJ Data round-trip suite, except: the Serato manual check above; downloading a real cloud-only file on save (the skip and the go-ahead are tested with the scan's flag; a real OneDrive/iCloud placeholder is a manual check); and the editor's look, which is checked by hand.

## Not in v1

- Renaming or moving files and folders from their Tags (e.g. `Artist/Album/01 Title.mp3`). It belongs with the post-v1 file-moving work.
- Editing lyrics; writing ReplayGain tags (see [Queue and playback](queue-and-playback.md)).
