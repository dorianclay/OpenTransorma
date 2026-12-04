# Cloud placeholders: OneDrive and iCloud Drive files-on-demand on macOS

Research for issue #13. It feeds the **Scanning and change detection** decision.
Question: which filesystem operations can the scanner run on a cloud-only
("dataless") file without downloading it, how does it detect such files, can it
do partial reads, and are file IDs stable?

Status: measured hands-on on 2026-12-04. Everything below was observed on one
Mac. Anything not measured is listed under "Not verified".

## TL;DR

1. **`lstat` is safe and detects placeholders reliably.** A cloud-only file has
   `SF_DATALESS` (`0x40000000`) in `st_flags`, `st_blocks == 0`, and the real
   `st_size` and `st_mtime`. This held for every file on both providers.
   `stat`, `lstat`, `scandir`/`DirEntry.stat`, `getattrlist`, `listxattr`,
   `ls -l`, `du`, `mdls` and NSURL resource values never hydrated anything.
2. **Partial reads are not possible.** `open()` is free. The **first `read()`
   of any size at any offset downloads the whole file** and blocks until it is
   done. A 1-byte read at offset 0 and a 64 KiB read from the middle both
   materialized all 24 MB of a FLAC. `ffprobe` does the same. So the 4×64 KiB
   audio key costs one full download per placeholder.
3. **The scanner can make hydration impossible instead of just avoiding it.**
   `setiopolicy_np(IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, IOPOL_SCOPE_PROCESS or THREAD, IOPOL_MATERIALIZE_DATALESS_FILES_OFF)`
   makes `read()` on a dataless file fail at once with `EDEADLK` (errno 11)
   and download nothing. `open()` still succeeds. This works on both providers.
4. **Inode numbers survived everything we could do locally:** rename, move
   into a subfolder, evict, and re-download, on both providers. `st_size` and
   `st_mtime` also survived evict and re-download unchanged, to the
   millisecond.
5. **Surprise: OneDrive downloads a placeholder when it is renamed or moved
   locally.** Within 5 s of a `mv`, the file was fully hydrated, and it was
   still hydrated 60 s later. An untouched control placeholder stayed dataless.
   iCloud kept renamed or moved placeholders dataless. This matters for any
   "Housekeeping" feature that renames or moves files: on OneDrive, each
   rename or move costs a full download.
6. **Spotlight (`mdls`) gave nothing on this Mac.** It does not hydrate, but it
   returned `(null)` for every attribute, including `kMDItemContentType`, even
   for fully local files in both test folders about 5 minutes after they were
   created. Spotlight works for system files (`/System/Library/Sounds/Ping.aiff`
   reports duration). The cloud folders do not seem to be indexed here
   (`mdutil -s` prints "Index is read-only" / "unknown indexing state").
   **Do not rely on Spotlight for duration or tags of placeholders.**

## Environment

- macOS 26.6.2 (25G83), Apple Silicon.
- OneDrive 26.228.1122, File Provider mode, at
  `~/Library/CloudStorage/OneDrive-Personal`.
- iCloud Drive with Optimize Mac Storage, at
  `~/Library/Mobile Documents/com~apple~CloudDocs`.
- Python 3 (`os`, `ctypes`), Swift 6.4, ffmpeg/ffprobe from Homebrew.

## Method

### Test files

Three files generated with ffmpeg. Each was copied under several prefixes so
that every test started from a fresh placeholder.

```sh
ffmpeg -f lavfi -i "anoisesrc=d=210:c=pink:a=0.3" -f lavfi -i "sine=f=440:d=210" \
  -filter_complex amix=inputs=2 -ac 2 -ar 44100 -c:a libmp3lame -b:a 256k -id3v2_version 3 \
  -metadata title="Probe MP3" -metadata artist="OT Probe Artist" -metadata album="OT Probe Album" probe.mp3   # 6,722,572 B
ffmpeg -f lavfi -i "anoisesrc=d=210:c=pink:a=0.3" -ac 2 -ar 44100 -c:a aac -b:a 256k \
  -metadata title=... probe.m4a                                                                              # 5,887,298 B
ffmpeg -f lavfi -i "anoisesrc=d=200:c=white:a=0.2" -ac 2 -ar 44100 -c:a flac \
  -metadata title=... probe.flac                                                                             # 24,039,807 B
```

In each provider, the probe folder `OpenTransorma-probe-20261204/` held
`{meta,r1,rmid,ffp}-probe.{mp3,m4a,flac}` and `id-probe.mp3`. Both providers
reported every item as uploaded (`ubiquitousItemIsUploaded == true`) within
about a minute. Both folders were deleted at the end.

### Evicting and downloading

`brctl evict`/`download` and `fileproviderctl evict`/`materialize` **no longer
exist** on macOS 26. Neither tool lists them, and calling them prints the usage
text. Instead, a 20-line Swift tool called the public Foundation API, which
worked for **both** providers, including OneDrive's File Provider domain:

```swift
try FileManager.default.evictUbiquitousItem(at: url)            // -> cloud-only
try FileManager.default.startDownloadingUbiquitousItem(at: url) // -> materialize
let v = try url.resourceValues(forKeys: [.ubiquitousItemDownloadingStatusKey,
          .ubiquitousItemIsUploadedKey, .fileSizeKey, .totalFileAllocatedSizeKey])
```

Eviction was confirmed four ways, and all four always agreed:

| Check | Local file | Evicted placeholder |
|---|---|---|
| `ls -lO` flags column | `-` | `compressed,dataless` |
| `stat -f %Xf` | `40` | `40000060` |
| `os.lstat(p).st_flags & 0x40000000` | 0 | set |
| `st_blocks` / `du -k` | 46960 / 23480 (FLAC) | 0 / 0 |
| `ubiquitousItemDownloadingStatus` | `Current` | `NotDownloaded` |

`0x40000060` = `SF_DATALESS | UF_TRACKED (0x40) | UF_COMPRESSED (0x20)`.
`UF_TRACKED` is set on local and dataless files alike in both providers.

### State probe used after every operation

```python
s = os.lstat(p)
dataless = bool(s.st_flags & 0x40000000)
# + s.st_ino, s.st_size, s.st_mtime, s.st_blocks, and `du -k p`
```

## Results

The results were the same for both providers unless a row says otherwise.
"Hydrated?" means `SF_DATALESS` cleared and `st_blocks` grew.

### Metadata operations on placeholders (`meta-*`)

| Operation | OneDrive | iCloud | Values returned |
|---|---|---|---|
| `ls -l`, `ls -lO` | not hydrated | not hydrated | real size and mtime |
| `stat` (CLI), `os.stat`, `os.lstat` | not hydrated | not hydrated | real `st_size`, `st_mtime`, `st_ino`; `st_blocks = 0` |
| `os.scandir` + `DirEntry.stat(follow_symlinks=False)` | not hydrated | not hydrated | same as lstat |
| `getattrlist` (`ATTR_CMN_FILEID\|MODTIME\|FLAGS`, `ATTR_FILE_TOTALSIZE\|ALLOCSIZE\|DATALENGTH`) | not hydrated | not hydrated | fileid = inode, totalsize = datalength = real size, allocsize = 0, flags `0x40000060` |
| `xattr` (list) | not hydrated | not hydrated | only `com.apple.provenance`; OneDrive also adds `com.apple.lastuseddate#PS`. No `com.apple.fileprovider.*` xattrs are visible. |
| NSURL resource values (status, size, allocated size) | not hydrated | not hydrated | `NotDownloaded`, allocated 0 |
| `mdls` (duration, authors, title, album, bitrate, sample rate, codecs, content type) | not hydrated, about 20–50 ms | not hydrated | **all `(null)`**, also for local files (see TL;DR 6) |

### Reads on placeholders

Every read hydrated the **whole** file, synchronously, before returning.
Afterwards `st_blocks` equalled the full allocation (for example 46960 for the
24 MB FLAC). Nothing changed between "right after" and "+3 s", so no
background download continued after the read returned. `open()` took
0.2–0.5 ms and hydrated nothing. Timings include the network download.

| Test | File | OneDrive | iCloud |
|---|---|---|---|
| 1 B at offset 0 (`r1-*`) | mp3 6.7 MB | full, 2.0 s | full, 0.99 s |
| | m4a 5.9 MB | full, 1.7 s | full, 0.96 s |
| | flac 24 MB | full, 3.9 s | full, 1.2 s |
| 64 KiB at size/2 (`rmid-*`) | mp3 | full, 1.9 s | full, 0.97 s |
| | m4a | full, 1.4 s | full, 0.96 s |
| | flac | full, **15.7 s** | full, 2.5 s |
| `ffprobe -show_entries format=duration:format_tags=title,artist` (`ffp-*`) | mp3 | full, 2.2 s | full, 1.0 s |
| | m4a | full, 2.4 s | full, 1.0 s |
| | flac | full, 5.8 s | full, 1.9 s |
| 1 B at offset 0 with `IOPOL_MATERIALIZE_DATALESS_FILES_OFF` | all three | **`EDEADLK` in 0.1 ms, still dataless** | **`EDEADLK` in 0.1 ms, still dataless** |

After hydration, `st_ino`, `st_size` and `st_mtime` were unchanged. Every
hydrated file's SHA-256 matched the original.

### File-ID (inode) stability

| Operation | OneDrive | iCloud |
|---|---|---|
| Evict, then re-download (`meta-*`) | inode, size and mtime unchanged | inode, size and mtime unchanged |
| Local rename in the same folder, hydrated file | inode unchanged | inode unchanged |
| Local rename, dataless file | inode unchanged; **file hydrated within 5 s** | inode unchanged, stays dataless |
| Local move into a new subfolder, hydrated file | inode unchanged | inode unchanged |
| Local move into a subfolder, dataless file | inode unchanged; **file hydrated within 5 s** | inode unchanged, stays dataless |
| Control: untouched dataless file, 60 s | stays dataless | (not repeated) |
| Rename or move made remotely (web or other device) | **not measured** | **not measured** |

We repeated the OneDrive rename and move hydration on a second pair of files
(`r1-probe.mp3` renamed, `r1-probe.m4a` moved into `sub/`). The result was the
same: both were hydrated at the first 5-second poll.

## Conclusions for the scanner

1. **Detection:** treat `st_flags & SF_DATALESS` (`0x40000000`) from
   `lstat`/`getattrlist`/directory enumeration as the placeholder signal. In
   Rust that is `std::os::macos::fs::MetadataExt::st_flags()`, or
   `getattrlistbulk` for fast directory walks. `st_blocks == 0` with
   `st_size > 0` is a consistent second signal. Do not use xattrs for this
   (there are none) or Spotlight (empty here).
2. **Safe calls:** `readdir`/`getattrlistbulk`, `stat`/`lstat`/`getattrlist`,
   `listxattr`, NSURL resource values, `open()`. Size, mtime and inode are
   real on placeholders. So the cheap identity signals (root-relative path,
   file ID, size, mtime) are all available without downloading.
3. **Unsafe calls:** any `read()`/`pread()`/`mmap` access on a dataless
   file, including every tag reader and `ffprobe`. One byte costs the whole
   file. **Partial reads are not viable on either provider**, so neither the
   audio key nor tag or duration extraction can be done for a placeholder
   without a full download.
4. **Belt and braces:** the scan and hash worker threads should call
   `setiopolicy_np(IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, IOPOL_SCOPE_THREAD, IOPOL_MATERIALIZE_DATALESS_FILES_OFF)`.
   A file can turn dataless between our `lstat` and our `read`. With this set,
   that race ends in `EDEADLK` rather than a silent download. Treat `EDEADLK`
   as "placeholder, defer". Use thread scope so playback threads, which must
   hydrate, are not affected.
5. **Placeholder Songs:** record path, file ID, size and mtime, and mark the
   audio key and tags as pending. Fill them in when the file becomes local for
   another reason (playback, user-initiated download). On macOS there is no
   cheap metadata source for placeholders on this Mac.
6. **Identity across renames:** inode is stable across local renames and
   moves and across evict and re-download on both providers. File ID + size +
   mtime is a good relink key for those cases. Remote-side renames are still
   unverified (see below).
7. **Housekeeping warning:** on OneDrive, renaming or moving a cloud-only file
   through the filesystem downloads it fully. Batch renames over a mostly
   cloud-only OneDrive library will download all of it. Warn the user, or
   restrict renames to local files.

## Not verified

- **Remote-side rename or move** (OneDrive web, another device, iCloud.com).
  Not possible from this machine without operating the owner's cloud accounts
  in a browser. Whether the local inode survives is unknown. File Provider
  generally keeps the item identity on a remote rename, but that is
  unmeasured.
- **Remote content change** (file re-uploaded from another device): expected
  to keep or replace the inode, and to change size/mtime. Not measured.
- **Spotlight on an indexed cloud folder.** Here `mdls` returned nothing
  even for local files. On a Mac where these folders are indexed, Spotlight
  might return duration and tags that were indexed while the file was local.
  This is not measured, and it is unlikely to cover files that were never
  local on that Mac.
- **Windows** (OneDrive Cloud Files API / `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`,
  iCloud for Windows): no Windows machine available.
- **Large libraries:** behaviour with thousands of placeholders, and any
  provider-side throttling of hydration requests.
- **Who triggers the OneDrive hydration on rename** (the OneDrive extension
  versus a system service). It is observable but not attributed. It may
  change between OneDrive versions; measured on 26.228.1122.
- `fileproviderctl`/`brctl` evict commands: absent on macOS 26. Older macOS
  versions may still have them; this does not affect the app.
