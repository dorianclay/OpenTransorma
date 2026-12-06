# Scanning and change detection

Spec for v1. Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md); storage is in [Library Database](library-database.md). Background research is on the `research/audio-hashing` and `research/cloud-placeholders` branches.

## What gets scanned

- **Audio, by extension:** `mp3`, `m4a`, `mp4`, `aac`, `alac`, `flac`, `ogg`, `oga`, `opus`, `wav`, `aif`, `aiff`.
- **Playlists:** `m3u`, `m3u8` (see [Playlist import](#playlist-import)).
- **Skipped:** hidden files and folders, `.opentransorma/`, and packages such as `.movpkg`. Symlinks are not followed.
- **Reported, not dropped:** files that can't be decoded (DRM, unsupported codec, corrupt) become **unimportable** and are listed in the Housekeeping Crate, with why (see [Unimportable files](#unimportable-files)).

## First scan

1. **Fast walk:** a metadata-only pass (`getattrlistbulk` / `readdir` + `lstat`; never `read`) lists every audio file almost immediately, with root-relative path, size, modified time, this device's file ID, and the cloud-only flag.
2. **Read Tags in the background:** worker threads read Tags, audio properties and the audio key for **local** files. A progress bar shows how far they've got, and the Library becomes browsable as Songs arrive. Target: a few minutes for 100k local files.
3. **Never download:** worker threads set `setiopolicy_np(IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, IOPOL_SCOPE_THREAD, IOPOL_MATERIALIZE_DATALESS_FILES_OFF)` on macOS. A read that hits a cloud-only file then fails with `EDEADLK`, which means "cloud-only, defer". Playback threads don't set it, because playback must download.

### Unimportable files

Reading one file (`tags::read_file`, then the decode check `playback::check_decodable`, then the audio key) has three readers: lofty for Tags and audio properties, Symphonia (the player) for the decode check, and the core's own parsers for the audio key and DJ Data.

- **lofty's junk window** is 64 KiB (`tags::MAX_JUNK_BYTES`; lofty's default is 1 KiB) for reading and for the write guard alike. An MP3 with more than 1 KiB of padding or junk between its ID3v2 tag and its first frame, or before its tag, is otherwise "not a recognised audio file" to lofty, though the player plays it.
- **Lenient MPEG reads (#120):** lofty 0.25.5 refuses a whole MP3 ("failed to parse Mpeg file") when a single ID3v2 frame is malformed, even in its best-attempt mode, and when a trailing APE tag's size is wrong. Byte-built fixtures (`tags/lenient/tests.rs`) show it for: a text frame with an invalid encoding byte, UTF-16 without a byte order mark or of odd length, invalid UTF-8; `COMM` or `USLT` shorter than its language; `COMM`, `TXXX`, `WXXX`, `OWNE`, `TIPL` with an invalid encoding; `POPM` without its rating; `TYER`/`TDRC` that isn't a date; `ETCO` with a bad timestamp format; a truncated `CHAP`/`CTOC`; a compressed frame that isn't zlib; an encrypted frame without a data length indicator; a frame whose group or length flags leave it no room. Symphonia skips such frames and plays the file. So when lofty refuses a file (for any reason but an empty or DRM-protected file) and the player decodes it as MPEG audio (MP1/MP2/MP3), `tags/lenient.rs` reads it instead: codec, sample rate, channels and duration from the player's headers; Tags from the ID3v2 tags at the start of the file, walked by the core's own parser, each frame test-parsed by lofty on its own, the frames lofty accepts rebuilt into a clean tag and read by lofty like any MP3 (with the ID3v1 tag, which counts when no ID3v2 frame survives). A dropped frame, and the reason lofty gave, are logged. The Song is imported as usual, with its audio key and the decode check. Its Tags are read-only: the write guard refuses it (see [Tag editing: Known limits](tag-editing.md#write-guard-details)).
- **Still Unimportable:** a file lofty refuses and the player can't decode either (an ID3v2.5 header, a bogus extended header, an ID3v2.2 tag marked compressed), or that isn't MPEG audio. lofty's `log` warning "Found a potential ID3v2 tag preceded by junk data, offset: 0" doesn't by itself mean a file is broken: lofty's tag *writer* finds every MP3's ID3v2 tag through that junk search (and its reader does when it isn't reading Tags), so it shows up for ordinary files too.
- **Why, stored:** `song.unimportable_cause` and `song.unimportable_detail` (`migration_unimportable.sql`) hold why each Unimportable Song is: the cause (`tags::UnimportableCause`) the Crate explains in plain words, and the reader's own message (lofty's error chain, or Symphonia's). Causes: `not_audio` (lofty doesn't recognise the format, or the player finds no format reader), `empty` (0 bytes), `damaged` (lofty or the player can't parse it), `unsupported` (an MP4 with an unsupported codec, or a codec the player lacks), `protected` (an MP4 marked DRM-protected). Both are cleared when the file is read. The migration also marks every Song already Unimportable `stale`, so the next tag reading reads it again: MP3s the lenient read now imports come in, and the rest get their reason.
- **Errors lofty returns as I/O errors** of kind `UnexpectedEof`, `InvalidData` or `InvalidInput` (a bad seek from a wrong tag size, a corrupt zlib stream) are the file's format, so the file is Unimportable (or read leniently); other I/O errors leave the Song to be tried again.

## Cloud-only Songs

- **Detection:** macOS uses `st_flags & SF_DATALESS` (`0x40000000`), with `st_blocks == 0 && st_size > 0` as a second signal. Size, modified time and file ID are real values on cloud-only files, so the cheap identity signals are always available.
- **Cached Tags are reused:** if the Library Database already has Tags for that path, size and modified time (e.g. scanned on another device and carried in the Snapshot), they are used. **No download is needed.**
- **Never read anywhere:** a cloud-only file whose Tags no device has read appears in the **Songs** and **Files** views with a cloud badge and its filename as the title. It stays **out of Facet views** until its Tags are known (as built, Files is the tree of every Song by folder: see [Browse](browse.md#cloud-only-songs-that-havent-been-read)). The Housekeeping Crate offers "312 cloud-only files not read yet (1.9 GB) · **Download & read**".
- **Reading later:** a cloud-only Song's Tags and audio key are read automatically whenever its file becomes local for another reason (playback, Download & read, a tag edit).
- **Partial reads are impossible:** on both OneDrive and iCloud, the first `read` of a cloud-only file downloads all of it. So no tag, duration or audio-key work can be done without a full download.
- **OneDrive renames:** renaming or moving a cloud-only OneDrive file on this machine downloads it (iCloud does not). Any future feature that moves or renames files must account for this.

## Download & read

The Housekeeping Crate's **Not read yet** section offers **Download & read** for the selected Songs or all of them (#111). It is the scanner's one read that downloads on purpose (`scan/download.rs`), marked the same way as the tag editor's confirmed saves of cloud-only files.

- **Plan:** `plan_download` takes the chosen Songs that are still present, cloud-only and `pending`, in path order, with their total size; the Crate confirms "*n* files (*size*) will be downloaded…" first. A read-only Library is refused.
- **Read:** `DownloadJob::read` reads one file exactly as the tag readers do (Tags, a decode check, the audio key), on a thread marked with `allow_downloads_on_this_thread` (macOS: `IOPOL_MATERIALIZE_DATALESS_FILES_ON` for the thread, restored after; elsewhere reads recall by default). The first `read` makes OneDrive or iCloud download the whole file and blocks until it has. The app runs it on a blocking worker, never the Library thread, one file at a time: each is a full download, and providers throttle many at once.
- **Record:** `record_download` records the result with the scan's own code (`read_tags::record`): the `song` columns, the tag cache, Facets, Album, search document and Recording, the audio key (and a fold into a Missing Song with the same audio), and `is_cloud_only = 0`, so artwork is read from the file from then on. As for the scan, only if the Song still has the size and modified time it had when planned and is still present: both survive a download unchanged on OneDrive and iCloud (research/cloud-placeholders). A Song that changed meanwhile stays Not read yet; its file is local now, so the next scan or the watcher reads it the ordinary way.
- **Failures don't stop the batch.** A file that downloads but can't be decoded becomes Unimportable, a Problem, as when a scan finds one. A file that couldn't be read (no network, the provider refused or `EDEADLK`, gone, no permission) stays Not read yet, and the reason is shown in the run's summary rather than stored: it isn't something to fix in the Library, and the next try may work.
- **Progress and Cancel:** progress after every file (count and bytes); Cancel stops before the next file. A download under way can't be interrupted: the read blocks until the provider is done.
- **Tests** use local files the Library records as cloud-only, as the scan's tests do, and fake readers for a provider that refuses or fails (`scan/download/tests.rs`). Real placeholders are the manual check below.

### Manual check on real placeholders (#46)

Not yet done. With a test Library whose Root Folder is in iCloud Drive (macOS), and another in OneDrive with Files On-Demand (macOS, and Windows for #46), never a personal music library:

1. Put 3 tagged audio files (one deliberately corrupt) in the Root Folder, open the Library, and let the scan finish. Free up space on all three (Finder **Remove Download**; OneDrive **Free up space**), then **Rescan**: the Crate lists 3 under Not read yet with the right total size, and nothing downloaded (`ls -lO` shows `dataless` on macOS; the cloud icon on Windows).
2. Select one, **Download & read…**, confirm: it downloads (the cloud icon goes), its Tags appear in Browse and Search, it leaves Not read yet, its artwork shows. `stat` before and after shows the same size and modified time (record this for OneDrive on Windows).
3. **Download & read all…** with the network off: both stay Not read yet with the provider's reason; nothing is marked Unimportable. Network on, run it again: the good file is read, the corrupt one is Unimportable under Problems.
4. With ten or more placeholders, **Cancel** after the first: the line says how many are left, and the rest stay Not read yet.
5. Open the same Library read-only on a second device: the buttons are off.

Record the results (provider, OS, file sizes, times per file, anything a provider did differently) here and in #46.

## Staying in step

- **When cached Tags are fresh:** while the file's path, size and modified time are unchanged. A changed size or modified time means re-read the file. **Tags win** and the cache is overwritten. Data the Library Database owns (Playlists, Plays, Recording links, Separator overrides) is never touched by a re-read.
- **On open:** a quick metadata-only re-check of the whole Root Folder, taking seconds for 100k files.
- **While open:** file watching (the `notify` crate: FSEvents, ReadDirectoryChangesW, inotify).
- **Waiting for writes to finish:** when another tool such as Serato or Mp3tag rewrites a file, wait until it has been unchanged for ~2 s, then re-read it. If that Song is open in the tag editor, the field-conflict prompt from [Tag editing](tag-editing.md) applies.
- **Manual:** a **Rescan** command.
- **Changed while cloud-only:** if the size or modified time of a cloud-only file changes, its cached Tags are marked stale and refreshed when the file is next local.
- **As built:**
  - **On open** and on **Rescan**, the full fast walk runs (with matching), then the tag readers read every `pending` or `stale` local Song. Measured: 1.4 s for a re-check of 100k unchanged files (release build, macOS, local SSD).
  - **Settling:** each path the watcher reports waits until it has had no events for 2 s and its size and modified time (by `lstat`) are the same as when last seen; a file still growing waits again.
  - **Settled paths** are looked at by `lstat` alone. An audio file at a Song's own path is recorded as the scan would record it (a changed size or modified time makes its Tags `stale`; a Missing Song whose file is back is present again), and the tag readers read it. Anything only matching can sort out runs the full scan instead: a new audio file (it may be a moved Song), a Song's file or folder gone, a folder no Song is in yet (new or renamed), a playlist file, or the OS saying events were lost (FSEvents "rescan subdirectories", a watcher error).
  - **Ignored:** paths outside the Root Folder, hidden ones (so publishing into `.opentransorma/` triggers nothing), packages, files the scan doesn't look at, and a folder that already holds Songs (its changed files are reported on their own).
  - Changes wait while the Library is scanning or reading Tags, and are dealt with once it is idle. A Library open read-only isn't watched. If the watcher can't start, that is logged and changes show on the next open or Rescan.
  - **Rescan** is a button on the Files page, offered while the Library is open for changes and disabled while it is busy.
  - **Deleting Songs** (a new Song folded into its Missing one, see [Matching](#matching-files-to-songs), and the Housekeeping Crate's Relink…, Swap in and Remove) always refreshes the Artists, Genres, Styles and Albums the deleted Songs were part of, so none is left without Songs.
  - **The tag editor's own writes** record the file's new size and modified time with its new Tags (see [Tag editing](tag-editing.md#editor-as-built-42)), so the watcher finds nothing to re-read. A change another tool makes while the editor is open is caught at save time: the editor sends the values it showed, and a field that differs on disk is the field-conflict prompt.

## Matching files to Songs

For each file seen, in order:

1. **Same root-relative path**: same Song.
2. **Same file ID on this device.** File IDs differ between devices, so they're stored per device (`song_file_id`), not once in the Snapshot. On Linux the file ID is the inode number plus the file's birth time, because Linux filesystems reuse a deleted file's inode number at once; a file whose filesystem records no birth time has no file ID.
3. **Same size + modified time + extension.**
4. **Same audio key** (local files only).

After that:

- A Song whose file has vanished and matches nothing becomes **Missing**. It is never deleted automatically.
- A new file matching nothing becomes a **new Song**.
- A file that matches **more than one** candidate is **unresolved**, and the Housekeeping Crate decides. The scanner never guesses.

How it works:

- **Candidates** are the Songs not seen at their path in this scan, whatever their status. Songs inside folders the walk couldn't list are left alone, never marked Missing.
- **Several matches:** if step 3 finds several Songs, the audio key may still single one out. Two files matching the same Song are both unresolved. An unresolved file gets no Song; it's recorded in `unresolved_match`, and its candidate Songs become `unresolved` until the Housekeeping Crate decides. Unresolved matches are worked out again on every scan.
- **Coming back:** a Song found again by any step keeps its id (so its Playlists and Plays), takes the new path and is present again. Its Tags are read again if it was Missing or its file changed.
- **The audio key** (`audio_key`, `audio_key_version`) is XXH3-128 over the format, the audio payload's length and four 64 KiB slices from inside the payload (the whole payload if it is shorter), with every tag region skipped: see the `research/audio-hashing` branch. The tag readers compute it for every local file they read.
- **When the scan reads a file:** only for step 4, only for a local file that steps 2–3 didn't settle, and only if some candidate has an audio key to compare. A file the scan couldn't key (cloud-only, say) becomes a new Song. When the tag readers later key it, and its audio is exactly one Missing Song's, it's folded into that Song (which keeps its id). This happens only if nothing refers to the new Song yet (no Playlists, Plays, Recording links, Separator overrides or review) and the Missing Song was last seen before the new one appeared.

## Playlist import

- **When:** on the first scan, and whenever a new playlist file appears in the Root Folder. Each import becomes a Playlist with `source = imported:<rel_path>`.
- **Resolving entries:**
  - relative to the playlist file's folder
  - with `#…` suffixes stripped
  - with absolute paths inside the Root Folder mapped to Songs
  - entries that can't be resolved are reported
- **Changes on disk:** if an imported playlist file changes later, the Housekeeping Crate offers to **re-import** it. In-app edits are never overwritten silently.
- **As built:**
  - The Playlist is named after the file (without its extension) and lands in the top-level **Imported** folder, in subfolders named after the file's folders.
  - Text: a UTF-8 byte-order mark is dropped; a file that isn't valid UTF-8 (`.m3u` or `.m3u8`) is read as Windows-1252. Lines end in LF, CRLF or CR; lines starting with `#` (`#EXTM3U`, `#EXTINF`…) are not entries.
  - Entries may be relative paths, absolute paths (`/…`, `C:\…`, `\\server\share\…`) or `file://` URLs (percent-decoded); backslashes are folder separators. An absolute path is mapped by removing this device's Root Folder from the front, or else everything up to a folder with the Root Folder's name (a playlist written on another device). Other URLs never resolve.
  - An entry is tried as written, then with everything from each `#` stripped (last `#` first), so `Track #1.mp3#0` finds `Track #1.mp3`.
  - Paths match Songs exactly, then after Unicode normalization (NFC vs NFD), then ignoring case if exactly one Song matches.
  - Every imported file is remembered in `playlist_import` with a fingerprint (size, modified time, SHA-256), so it is imported once, even if its Playlist is deleted. A changed size or modified time with the same contents just updates the fingerprint. Different contents set `changed_at` for the Crate; the Playlist is left alone.
  - Unresolved entries are left out of the Playlist and stored in `playlist_import_unresolved` (position and text) for the Crate.
  - Never downloads: a new cloud-only playlist file is imported once a scan finds it local; a cloud-only imported file whose size or modified time changed is flagged without being read.

## Not yet verified

- **Windows:** cloud-only files would be detected by `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS` (available from directory enumeration), with downloads blocked by the Cloud Files API's equivalent policy. To be tested on real hardware as part of the Windows CI and packaging work.
- **Linux:** treated as having no cloud-only files.
- **Remote renames and moves** (OneDrive web, another device): whether this device's file ID survives one is unknown. Steps 3–4 of the matching order cover it.
- **Full-library scale and provider throttling** during Download & read, and the [manual check on real placeholders](#manual-check-on-real-placeholders-46).
- **The album that prompted the lenient read (#120):** MP3s that play but lofty refused with "failed to parse Mpeg file". Which byte layout they have is unknown; the fixtures cover every way we found lofty 0.25.5 to refuse a file the player plays. Check on the real files that they are imported, with Tags and duration, after a rescan; if not, the Crate's Details now shows lofty's whole error chain, which names the part it stopped at.
