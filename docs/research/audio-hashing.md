# Audio-content hashing for Song identity

Research for issue #5. Question: how do we hash each supported format over its
**audio data only**, so the hash survives tag edits (OpenTransorma, Mp3tag, Serato)
but changes when the audio changes, at 100k files, without forcing OneDrive
downloads?

Status: research only. Claims are tagged with their source. "(unverified)" marks
anything I could not trace to a primary source.

## TL;DR

1. **Hash the container's audio payload as raw bytes. Do not hash decoded PCM.**
   Every format below has a well-defined byte range or packet sequence that tag
   editors leave alone. Parsing that range costs a few header reads. Decoding costs
   CPU time and depends on the decoder version.
2. **Use a sampled "audio key" by default, with a full-payload hash on demand.**
   `audio_key = H(format_tag ‖ payload_length ‖ 4 × 64 KiB slices of the payload at fixed fractions)`.
   That is about 256 KiB of I/O per file, or about 25 GiB for 100k files. Compute
   the full-payload hash only when the key is ambiguous, for example in duplicate
   detection.
3. **Hash function: XXH3-128.** It is fast (about 30–60 GB/s, so I/O is the only
   real cost). The 128-bit width makes accidental collisions irrelevant. Nobody is
   attacking this, so a cryptographic hash buys nothing. Store an `algo_version`
   with the hash.
4. **Never read a cloud placeholder just to hash it.** Detect placeholders from
   directory-enumeration metadata. Relink moved files with cheap signals first
   (file ID, size, mtime, name). Compute the audio key opportunistically
   whenever the file is local anyway (after a play, a tag read, or a tag write
   by us).

## 1. What the formats and tag editors actually do

### Where the audio lives

| Format | Tag regions to skip | Audio payload to hash | Gotchas |
|---|---|---|---|
| **MP3** | ID3v2 at the start (10-byte header with synchsafe size, plus 10 more bytes if the footer flag is set). An appended ID3v2 (footer `3DI`) at the end. ID3v1 (last 128 bytes, `TAG`). APEv2 (32-byte footer `APETAGEX`, placed after the last audio frame and before ID3v1 [APEv2]). Lyrics3v2 (`LYRICS200`) (unverified detail). | From the first valid MPEG frame sync after the ID3v2 tag to the end of the last frame before the trailing tags. **Skip the first frame if it is a Xing/Info/VBRI frame.** The LAME tag inside it carries ReplayGain fields and CRCs that some tools rewrite (unverified which taggers do this). | Serato data lives in ID3v2 GEOB frames [serato-tags], which are skipped. **MP3Gain changes the audio frames themselves** ("done on the data itself", adjusting gain per frame) and stores undo data in APEv2 [MP3Gain]. The hash *should* change in that case, because the audio did change. Junk bytes or padding between the tag and the first frame: always resync on a frame header. |
| **M4A/MP4** | `moov/udta/meta/ilst`, `free`/`skip` atoms, everything in `moov` | The **sample bytes the sample tables point to**, read through `stco`/`co64` + `stsz` + `stsc` for the audio `trak`. A simpler fallback is the body of `mdat`. | When a tagger grows `ilst` and `moov` sits before `mdat`, it shifts `mdat` and **rewrites every `stco`/`co64` offset**. Mutagen does exactly this in `__update_offsets` [mutagen-mp4]. So never hash file offsets or `moov` bytes. Hashing the `mdat` body is safe against this, but it is not robust if a remuxer interleaves non-audio data. Serato writes `----:com.serato.dj:*` freeform atoms inside `ilst` [serato-fmt]. |
| **FLAC** | All metadata blocks: STREAMINFO, PADDING, VORBIS_COMMENT, PICTURE, and so on. Each has a 4-byte header with a last-block flag and a 24-bit length. Some tools also append ID3v1/v2 (unverified how common this is). | From the byte after the last metadata block to EOF, minus any trailing `TAG`/ID3 tag. | "One or more metadata blocks MUST be present before any audio frames" [RFC 9639 §8]. PADDING exists so tag edits do not rewrite the file [RFC 9639 §8.3]. Serato writes into VORBIS_COMMENT [serato-fmt]. For the STREAMINFO MD5, see "FLAC STREAMINFO MD5" below. |
| **Ogg Vorbis / Opus** | Header packets: Vorbis has 3 (identification, comment, setup), Opus has 2 (OpusHead, OpusTags). | The **body bytes of the pages** (the segment data, not the 27+n-byte page headers) of every page after the one where the last header packet completes. | When a tagger changes the comment packet's size, it rewrites the header pages and **renumbers every later page, which also changes their CRCs**. The page data and granule positions stay the same [mutagen-ogg `OggPage.renumber`]. Page headers contain `page_sequence_number` and a CRC "of the page (including header…)" [RFC 3533 §6], so **page headers must be excluded**. Opus guarantees that the comment header "MUST finish the page on which it completes" and that "all subsequent pages are audio data pages" [RFC 7845 §3]. Vorbis also requires audio to start on a fresh page (unverified; Vorbis I spec, App. A). Hash only the stream serial of the audio logical stream. Serato writes VorbisComment fields [serato-fmt]. |
| **WAV** | Every RIFF chunk except `data`: `LIST/INFO`, `id3 `/`ID3 `, `bext`, `iXML`, `cue `, `PEAK`, `JUNK`, and so on. | The body of the `data` chunk (honor odd-length pad bytes; handle `RF64`/`ds64` for files over 4 GiB). | Tag editors may reorder chunks or move `data`. Locate it by walking the chunks, never by fixed offset. Serato's WAV storage is undocumented [serato-fmt]. Assume an ID3 chunk. |
| **AIFF/AIFC** | Every chunk except `SSND`: `ID3 `, `NAME`, `AUTH`, `ANNO`, `COMT`, `MARK`, and so on. | The `SSND` body after its 8-byte `offset`/`blockSize` prefix, starting at `offset`. | Serato uses ID3 GEOB frames for AIFF, the same as MP3 [serato-fmt]. These sit in the `ID3 ` chunk and are skipped. |

For every format, mix `payload_length` into the hash. It is free once the payload
has been located, and it separates same-prefix edits (trims, fades) from the
original.

### FLAC STREAMINFO MD5

STREAMINFO carries an "MD5 checksum of the unencoded audio data", computed over
interleaved, signed, little-endian, byte-aligned samples. "A value of `0` signifies
that the value is not known" [RFC 9639 §8.2]. It sits in the first 42 bytes of the
file, so reading it is nearly free.

- **Pro:** It identifies the *PCM*, so it survives re-encoding at a different
  compression level.
- **Con:** It is encoder-asserted. It can be 0, and tools are not obliged to keep
  it in sync. It can also collide when two FLAC files hold identical PCM.
- **Use it as an extra signal (a free relink hint), not as the identity hash.**
  Treating it as "the hash for FLAC" would give FLAC different semantics from
  every other format.

### Existing implementations

- **beets `duplicates -C`** runs an external command per file and uses the
  "command's entire output" as the checksum. The default is
  `ffmpeg -i {file} -f crc -`. The result is cached in the DB as flexattrs
  [beets-dup]. ffmpeg's `crc`/`hash` muxers convert audio to "signed 16-bit raw
  audio" before hashing by default [ffmpeg-formats]. So beets hashes *decoded*
  audio: correct, but it costs a full decode and depends on the decoder.
  beets does not otherwise identify files by content (unverified beyond the
  duplicates plugin).
- **ffmpeg `-map 0:a -c copy -f hash` / `streamhash` / `framemd5`** hash the
  audio stream (with `-c copy`, the compressed packets). This makes a good
  **test oracle** for our parser: our payload hash should change exactly when
  ffmpeg's packet hash changes. The algorithm list includes MD5, SHA-2 family,
  CRC32, murmur3 and others; xxHash is not on it [ffmpeg-formats]. Packet-level
  behavior with `-c copy` is not spelled out in the docs (unverified).
- **MusicBrainz Picard / AcoustID (Chromaprint)** produce a *perceptual*
  fingerprint from decoded audio. It is fuzzy by design (it matches different
  encodes of the same recording). That makes it wrong for file identity, though
  it may help a later "find the same recording" feature (unverified details; no
  primary source fetched).
- **mutagen** (Python) or **lofty** (Rust), **TagLib** (C++) and **ATL** (.NET)
  already parse every one of these containers. Most expose the audio offset and
  length. We can reuse their parsers, or port the boundary logic, on whichever
  stack wins.

## 2. Full vs. partial (sampled) hashing

### Cost at 100k files

Assume an average file size of about 10 MB, so roughly 1 TB in total.

| Strategy | Bytes read | Local SSD (~2 GB/s) | HDD (~150 MB/s) | OneDrive placeholders |
|---|---|---|---|---|
| Full payload | ~1 TB | ~8–10 min | ~2 h | **Downloads the whole library.** Not acceptable. |
| Sampled key (header parse + 4 × 64 KiB) | ~25–30 GiB, plus 100k × several small seeks | ~15–60 s, seek-bound | ~10–20 min, seek-bound | Still hydrates each file it touches (see §3) |
| Cheap signals only (stat) | 0 | Directory enumeration only | Same | **No download** |

Hashing CPU time is negligible. XXH3/XXH128 run at about 30 GB/s on SSE2 and
about 58 GB/s on AVX2 (i7-9700K), while SHA-1 runs at 0.8 GB/s [xxHash]. The
disk is always the bottleneck.

### Collision risk

- **Hash function:** With 128 bits and n = 10⁵, the chance of an accidental
  collision is about n²/2¹²⁹ ≈ 10⁻²⁹. Even a 64-bit hash gives ≈ 3 × 10⁻¹⁰.
  Ignore it.
- **Sampling** is the real risk. Two *different* audio payloads collide only if
  they have the **same byte length and identical bytes at all sampled slices**.
  Realistic cases:
  - Encoded digital silence is byte-identical across tracks made with the same
    encoder settings. **Do not sample only the head or tail.** Sample interior
    fractions (for example 1/8, 3/8, 5/8, 7/8 of the payload) and include the
    length.
  - A local edit that keeps the length the same (fixing a click, a lossless
    patch) and falls between slices. This is rare for music libraries, and it is
    arguably the "same song" anyway.
  - True duplicates (the same file in two folders). This is not a collision: the
    path disambiguates them, and the duplicate is a useful signal.
- **Decision:** The sampled key is good enough for **relinking** a vanished path
  to a newly appeared path, because the candidate set is tiny. Fall back to the
  full-payload hash only when two or more candidates share a key, and in the
  explicit "find duplicates" feature.

## 3. Avoiding cloud downloads (OneDrive Files On-Demand)

### Any read hydrates the file

- **Windows:** The Cloud Files API resolves the hydration policy as
  `max(app policy, provider policy)`. The default is *progressive*, and a
  "full hydration sync engine" means the file is "fully hydrated on first
  access" [cfapi-engine]. A developer reported that even a 1-byte read of a
  placeholder triggers full background hydration. A community answer said no
  provider implements partial hydration [msqa-partial] (community source,
  unverified for current OneDrive). **Assume a sampled read costs a full
  download.** Background hydration also raises an interactive toast, and the
  user can block our app from automatic downloads in Settings [cfapi-engine].
  That is one more reason never to hash placeholders silently.
- **macOS:** OneDrive uses Apple's File Provider ("dataless" files). Reading a
  dataless file materializes it. `stat`/`getattrlist` can also materialize
  dataless *parent directories* [eclectic-dataless, TN3150 (body not retrievable
  by fetch)]. Whether File Provider supports partial materialization is
  unverified.

### Detecting placeholders without hydrating them

- **Windows:** `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS` (0x00400000) means the file
  is "not fully present locally… reading the file… will cause at least some of
  the file… content to be fetched". `FILE_ATTRIBUTE_RECALL_ON_OPEN` (0x00040000,
  enumeration-only) means opening it fetches data. `PINNED` (0x00080000) and
  `UNPINNED` (0x00100000) express the user's "always keep" or "free up space"
  intent [win-attrs]. All of these come back from `FindFirstFileEx` and
  `GetFileInformationByHandleEx` without hydration.
  `CfGetPlaceholderStateFromAttributeTag(attrs, reparseTag)` maps them to
  `CF_PLACEHOLDER_STATE_PLACEHOLDER` / `PARTIAL` / `PARTIALLY_ON_DISK` /
  `IN_SYNC` [cfapi-state].
- **macOS:** `lstat()` sets `st_flags & SF_DATALESS` (0x40000000) for dataless
  files. This is community-verified and not in public man pages [vykar-118,
  eclectic-dataless]. `URLResourceKey.ubiquitousItemDownloadingStatusKey`
  (`notDownloaded` / `downloaded` / `current`) is the Foundation-level check
  (fetch returned no body; values from Apple API naming, unverified for
  third-party File Provider domains).
- **Linux:** No standard placeholder mechanism (the OneDrive client there syncs
  fully). Treat every file as local.

### Cheap signals, available without reading content

From directory enumeration or `stat`: size, mtime, ctime/birthtime, name and
extension, the **file ID** (`st_ino` on APFS, the NTFS FileId from
`FILE_ID_INFO`), and the placeholder flags. A Finder or Explorer move or rename
within the same volume normally keeps the file ID, size and mtime. That covers
the most common "moved outside the app" case with zero reads. Whether OneDrive's
File Provider and Cloud Files placeholders keep inode/FileId across a rename
done through the provider is unverified, so test it.

## 4. Recommended algorithm

```
Song identity  = (root-relative path) + audio_key   [+ optional full_hash]
audio_key      = XXH3-128( "OTv1" ‖ format ‖ payload_len ‖ slice(1/8) ‖ slice(3/8) ‖ slice(5/8) ‖ slice(7/8) )
                 slice = 64 KiB of payload bytes (whole payload if < 256 KiB)
full_hash      = XXH3-128( "OTv1-full" ‖ format ‖ entire payload )   -- lazily, on demand
FileRecord     = { path, file_id, size, mtime, is_placeholder, audio_key?, full_hash?, flac_md5? }
```

"Payload" means the byte sequence defined per format in §1: MP3 frames minus the
Xing/Info frame, MP4 audio-track samples in sample-table order, FLAC frames, Ogg
audio-page bodies, WAV `data`, AIFF `SSND` samples.

**Scan / rescan:**

1. **Enumerate** roots. Collect path, file ID, size, mtime and placeholder state
   from enumeration only. Do not open files.
2. **Unchanged:** If the path is known and size and mtime are equal, nothing
   changed. Do nothing.
3. **Changed in place:** If the path is known but size or mtime changed (a tag
   edit), keep the identity. If the file is local, recompute `audio_key`. It
   should be unchanged for a tag edit. If it differs, the audio was replaced
   (re-encode, MP3Gain): keep the Song but log or flag it. If the file is a
   placeholder, mark it `audio_key_stale` and do not read it.
4. **Vanished + appeared** in the same scan, so they are relink candidates.
   Match in order:
   1. Same **file ID** → relink. No read needed.
   2. Same **size + mtime** (+ extension) and a unique match → relink. No read
      needed.
   3. Otherwise, if both sides are local (or the user opted into downloads),
      compute the `audio_key` of the new file and match it against stored keys of
      vanished Songs. Resolve multiple matches with `full_hash`, then with the
      filename.
   4. If the new file is a placeholder and steps 1–2 failed, queue it as
      "unresolved, awaiting local copy". Do not create a duplicate Song yet, or
      create a provisional one and merge it later.
5. **Opportunistic hashing:** Whenever the app already has the file local
   (playback, a tag read on a hydrated file, our own tag write, a file the user
   pinned), compute `audio_key` in the same pass. On first import of a fully
   local library, compute keys in a low-priority background queue (about 30 s to
   a few minutes per 100k files on SSD).
6. **Bulk placeholder hashing** happens only on explicit user action
   ("Download and verify library"), with a progress UI and respect for
   `UNPINNED` files.
7. **Robustness:** If a parser fails or a format is unknown, fall back to
   `H(whole file)`, marked `kind=whole-file` so it is never compared with
   payload keys. Version the scheme (`OTv1`) so parser fixes can trigger
   re-keying.

### Per-format recommendation summary

| Format | Hash over | Extra free signal |
|---|---|---|
| MP3 | Frames after ID3v2, before APE/Lyrics3/ID3v1; skip Xing/Info/VBRI frame | LAME "music CRC" (unverified usefulness) |
| M4A | Audio `trak` samples through stbl (fallback: `mdat` body) | Sample count and timescale (duration) from `mdhd`, in `moov` |
| FLAC | Frames after the last metadata block, minus trailing ID3 | STREAMINFO MD5 (if ≠ 0), total samples |
| Ogg Vorbis/Opus | Page *bodies* after the last header page, audio serial only | Last-page granule position (duration) |
| WAV | `data` chunk body | `fmt ` chunk |
| AIFF | `SSND` samples (after offset) | `COMM` numSampleFrames |

### Testing

Build a fixture matrix: for each format, the original, plus a re-tag with
Mp3tag, a re-tag with mutagen growing tags past the padding (this forces
`stco` rewrites and Ogg renumbering), a Serato-analysed copy, and an MP3Gain'd
copy. Assert that the key is stable across all but MP3Gain and re-encodes.
Cross-check each file with `ffmpeg -map 0:a -c copy -f streamhash`.

## Open questions (for follow-up tickets)

- Measure OneDrive on macOS and Windows: does a 64 KiB read at an offset hydrate
  the whole file? Do file IDs survive a provider-side rename?
- Does any common tagger (foobar2000, Mp3tag, Serato) rewrite the LAME/Xing
  frame? If not, we could include it.
- Can duration be read from Spotlight (`kMDItemDurationSeconds`) or the Windows
  property store for placeholders without hydration? That would add a cheap
  relink signal.

## Sources

- [RFC 9639] FLAC spec, §8, §8.2, §8.3. https://www.rfc-editor.org/rfc/rfc9639.html
- [RFC 3533] Ogg encapsulation, §6. https://www.rfc-editor.org/rfc/rfc3533.html
- [RFC 7845] Ogg Opus, §3, §4. https://www.rfc-editor.org/rfc/rfc7845.html
- [APEv2] https://wiki.hydrogenaudio.org/index.php?title=APEv2_specification
- [MP3Gain] https://wiki.hydrogenaudio.org/index.php?title=MP3Gain
- [ID3v2.4] https://id3.org/id3v2.4.0-structure (site returned HTTP 500 during research; header and footer details from the spec as commonly implemented, unverified here)
- [serato-tags] https://github.com/Holzhaus/serato-tags
- [serato-fmt] https://github.com/Holzhaus/serato-tags/blob/main/docs/fileformats.md
- [mutagen-mp4] `MP4Tags.__update_offsets` updates all `stco`/`co64` (and `tfhd`). https://github.com/quodlibet/mutagen/blob/main/mutagen/mp4/__init__.py
- [mutagen-ogg] `OggPage.renumber`: "No adjustment will be made to the data in the pages nor the granule position; only the page number, and so also the CRC." https://github.com/quodlibet/mutagen/blob/main/mutagen/ogg.py
- [beets-dup] https://beets.readthedocs.io/en/stable/plugins/duplicates.html
- [ffmpeg-formats] crc, hash, framehash, framemd5, streamhash muxers. https://ffmpeg.org/ffmpeg-formats.html
- [xxHash] benchmark table. https://github.com/Cyan4973/xxHash
- [win-attrs] https://learn.microsoft.com/en-us/windows/win32/fileio/file-attribute-constants
- [cfapi-state] https://learn.microsoft.com/en-us/windows/win32/api/cfapi/nf-cfapi-cfgetplaceholderstatefromattributetag
- [cfapi-engine] Hydration policies and toasts. https://learn.microsoft.com/en-us/windows/win32/cfapi/build-a-cloud-file-sync-engine
- [msqa-partial] https://learn.microsoft.com/en-us/answers/questions/1285988/cfapi-how-to-hydrate-placeholder-file-partially
- [TN3150] https://developer.apple.com/documentation/technotes/tn3150-getting-ready-for-data-less-files
- [eclectic-dataless] https://eclecticlight.co/2023/10/29/last-week-on-my-mac-dataless-files-arrive/
- [vykar-118] https://github.com/borgbase/vykar/issues/118
- [onedrive-mac] https://techcommunity.microsoft.com/blog/onedriveblog/inside-the-new-files-on-demand-experience-on-macos/3058922
