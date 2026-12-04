# Scanning and change detection

Spec for v1. Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md); storage is in [Library Database](library-database.md). Background research is on the `research/audio-hashing` and `research/cloud-placeholders` branches.

## What gets scanned

- **Audio, by extension:** `mp3`, `m4a`, `mp4`, `aac`, `alac`, `flac`, `ogg`, `oga`, `opus`, `wav`, `aif`, `aiff`.
- **Playlists:** `m3u`, `m3u8` (see [Playlist import](#playlist-import)).
- **Skipped:** hidden files and folders, `.opentransorma/`, and packages such as `.movpkg`. Symlinks are not followed.
- **Reported, not dropped:** files that can't be decoded (DRM, unsupported codec, corrupt) become **unimportable** and are listed in the Housekeeping Crate.

## First scan

1. **Fast walk:** a metadata-only pass (`getattrlistbulk` / `readdir` + `lstat`; never `read`) lists every audio file almost immediately, with root-relative path, size, modified time, this device's file ID, and the cloud-only flag.
2. **Read Tags in the background:** worker threads read Tags, audio properties and the audio key for **local** files. A progress bar shows how far they've got, and the Library becomes browsable as Songs arrive. Target: a few minutes for 100k local files.
3. **Never download:** worker threads set `setiopolicy_np(IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, IOPOL_SCOPE_THREAD, IOPOL_MATERIALIZE_DATALESS_FILES_OFF)` on macOS. A read that hits a cloud-only file then fails with `EDEADLK`, which means "cloud-only, defer". Playback threads don't set it, because playback must download.

## Cloud-only Songs

- **Detection:** macOS uses `st_flags & SF_DATALESS` (`0x40000000`), with `st_blocks == 0 && st_size > 0` as a second signal. Size, modified time and file ID are real values on cloud-only files, so the cheap identity signals are always available.
- **Cached Tags are reused:** if the Library Database already has Tags for that path, size and modified time (e.g. scanned on another device and carried in the Snapshot), they are used. **No download is needed.**
- **Never read anywhere:** a cloud-only file whose Tags no device has read appears in the **Songs** and **Files** views with a cloud badge and its filename as the title. It stays **out of Facet views** until its Tags are known. The Housekeeping Crate offers "312 cloud-only files not read yet (1.9 GB) · **Download & read**".
- **Reading later:** a cloud-only Song's Tags and audio key are read automatically whenever its file becomes local for another reason (playback, Download & read, a tag edit).
- **Partial reads are impossible:** on both OneDrive and iCloud, the first `read` of a cloud-only file downloads all of it. So no tag, duration or audio-key work can be done without a full download.
- **OneDrive renames:** renaming or moving a cloud-only OneDrive file on this machine downloads it (iCloud does not). Any future feature that moves or renames files must account for this.

## Staying in step

- **When cached Tags are fresh:** while the file's path, size and modified time are unchanged. A changed size or modified time means re-read the file. **Tags win** and the cache is overwritten. Data the Library Database owns (Playlists, Plays, Recording links, Separator overrides) is never touched by a re-read.
- **On open:** a quick metadata-only re-check of the whole Root Folder, taking seconds for 100k files.
- **While open:** file watching (the `notify` crate: FSEvents, ReadDirectoryChangesW, inotify).
- **Waiting for writes to finish:** when another tool such as Serato or Mp3tag rewrites a file, wait until it has been unchanged for ~2 s, then re-read it. If that Song is open in the tag editor, the field-conflict prompt from [Tag editing](tag-editing.md) applies.
- **Manual:** a **Rescan** command.
- **Changed while cloud-only:** if the size or modified time of a cloud-only file changes, its cached Tags are marked stale and refreshed when the file is next local.

## Matching files to Songs

For each file seen, in order:

1. **Same root-relative path**: same Song.
2. **Same file ID on this device.** File IDs differ between devices, so they're stored per device (`song_file_id`), not once in the Snapshot.
3. **Same size + modified time + extension.**
4. **Same audio key** (local files only).

After that:

- A Song whose file has vanished and matches nothing becomes **Missing**. It is never deleted automatically.
- A new file matching nothing becomes a **new Song**.
- A file that matches **more than one** candidate is **unresolved**, and the Housekeeping Crate decides. The scanner never guesses.

## Playlist import

- **When:** on the first scan, and whenever a new playlist file appears in the Root Folder. Each import becomes a Playlist with `source = imported:<rel_path>`.
- **Resolving entries:**
  - relative to the playlist file's folder
  - with `#…` suffixes stripped
  - with absolute paths inside the Root Folder mapped to Songs
  - entries that can't be resolved are reported
- **Changes on disk:** if an imported playlist file changes later, the Housekeeping Crate offers to **re-import** it. In-app edits are never overwritten silently.

## Not yet verified

- **Windows:** cloud-only files would be detected by `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS` (available from directory enumeration), with downloads blocked by the Cloud Files API's equivalent policy. To be tested on real hardware as part of the Windows CI and packaging work.
- **Linux:** treated as having no cloud-only files.
- **Remote renames and moves** (OneDrive web, another device): whether this device's file ID survives one is unknown. Steps 3–4 of the matching order cover it.
- **Full-library scale and provider throttling** during Download & read.
