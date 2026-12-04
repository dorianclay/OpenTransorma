# Tag read/write libraries that keep DJ data intact

Research for issue #3. Researched 2026-12-04. Sources: library source code (shallow clones of each default branch on that date), changelogs, and the libraries' own issue trackers. Where a claim comes from reading source, the file is named.

## Question

Which tag libraries can read **and write** MP3 (ID3v2.3/2.4), M4A (with freeform `----` atoms), FLAC/Ogg/Opus (Vorbis comments), AIFF (ID3 chunk) and WAV (RIFF INFO plus `id3 ` chunk)? For each one we need to know:

- Does it support multi-value fields natively?
- Do writes preserve unknown frames and atoms, Serato's in particular?
- What corruption bugs are known?
- Is it maintained, and under what licence?

And how would a round-trip test suite prove a write is safe?

## Short answer

- **TagLib (C++) is the reference choice.** It is the most complete and best maintained. It keeps every ID3 frame it reads, duplicates included, and keeps MP4 freeform atoms with their data type. It is licensed LGPL-2.1 / MPL-1.1. Use it directly from Qt/C++, through `taglib-wasm` from Electron, or through FFI from Flutter.
- **lofty is the best pure-Rust option** for Tauri. It is MIT/Apache, very active, and covers every format we need, including RIFF INFO and AIFF text chunks. Its write path has some sharp edges that the app must work around (see below).
- **mutagen (Python, GPL-2.0+) has an open bug that hits this library directly.** Issue #754 says that on load, mutagen drops duplicate `GEOB` frames with the same description. Mixed In Key writes such duplicates next to Serato's, so the next save deletes the Serato cue points.
- **ATL.NET (MIT, very active) is the .NET pick.** TagLibSharp is effectively unmaintained: its last release was in 2022 and MP4 corruption bugs are open.
- **Not suitable as the writer:** music-metadata (it writes ID3v2.4 only, and editing an existing v2.3 tag requires `replaceId3`, which discards frames it doesn't know), node-taglib-sharp (open bug: a save can copy the whole file into the tag), and rust-id3 (archived).
- **No library makes writes safe on its own.** Every candidate has a default that can lose Serato data. The worst is converting ID3v2.3 to v2.4 or back, because each library drops some frames during that conversion. The app must (a) always write ID3 in the version it read, (b) treat DJ data as opaque, and (c) check Serato payloads after every write and roll back when they differ.

## Where Serato stores its data

From [Holzhaus/serato-tags `docs/fileformats.md`](https://github.com/Holzhaus/serato-tags/blob/master/docs/fileformats.md):

| Container | Storage |
|---|---|
| MP3, AIFF | ID3v2 `GEOB` frames: `Serato Overview`, `Serato Analysis`, `Serato Autotags`, `Serato Markers_`, `Serato Markers2`, `Serato BeatGrid`, `Serato Offsets_` (MP3 only) |
| WAV | Same GEOB frames, inside the RIFF `id3 ` chunk (confirmed by a Serato WAV user in [atldotnet#165](https://github.com/Zeugma440/atldotnet/issues/165)) |
| MP4/M4A | Freeform atoms `----:com.serato.dj:{analysisVersion,autgain,beatgrid,markers,markersv2,overview,relvol,videoassociation}`. Values are base64 text. `markers` and `markersv2` have line breaks every 72 characters. |
| FLAC | Vorbis comments `SERATO_ANALYSIS`, `SERATO_MARKERS_V2`, … (base64) |
| Ogg Vorbis | Vorbis comments with **lowercase** keys: `serato_markers2`, … |

Real files also contain extra data that the libraries treat as invalid ([mutagen#754](https://github.com/quodlibet/mutagen/issues/754)):

- A second `GEOB` with the **same description** but MIME type `application/json`, probably written by Mixed In Key. This breaks the ID3 spec but is common.
- An `RVA2` frame that holds only the identifier `SeratoGain\0` and no channel data.

`RVA2` exists only in ID3v2.4. Every library below drops it when it writes ID3v2.3.

## Comparison

Legend: R = read, W = write. "Preserves" means the data survives a save of an unrelated field.

| | TagLib 2.3.2 | lofty 0.25.5 | mutagen 1.48.1 | ATL.NET 7.23 | TagLibSharp 2.3.0 | node-taglib-sharp 6.0.3 | music-metadata 13.0.5 |
|---|---|---|---|---|---|---|---|
| Language | C++ | Rust | Python | C# | C# | TS | TS |
| Licence | LGPL-2.1 / MPL-1.1 | MIT OR Apache-2.0 | GPL-2.0-or-later | MIT | LGPL-2.1 | LGPL-2.1 | MIT |
| Last release | 2026-09 | 2026-10 (main pushed 2026-12-03) | 2026-06 | 2026-12-03 | **2022-07** | 2026-04 | 2026-12 |
| MP3 ID3v2.3/2.4 RW | yes | yes | yes | yes | yes | yes | writes **v2.4 only** |
| M4A freeform RW | yes, keeps data type | yes (`AtomIdent::Freeform`, `AtomData::Unknown`) | yes (`MP4FreeForm` keeps `dataformat`) | yes, rebuilt from string model | yes | yes | yes (iTunes mapping) |
| FLAC / Ogg / Opus RW | yes | yes | yes | yes | yes | yes | yes |
| AIFF RW | ID3 chunk only | ID3 chunk and text chunks | ID3 chunk only | yes | yes | yes | **no write** |
| WAV RW | ID3 chunk, INFO, BEXT, iXML | ID3 chunk, INFO | **ID3 chunk only** (no INFO) | ID3, INFO, BEXT, iXML, … | yes | yes | ID3v2.4 only |
| Native multi-value | yes (`StringList`; ID3 written with null separators even in v2.3, as Mp3tag does) | yes (null-separated text, repeated Vorbis keys) | yes (lists; v2.3 joins with `/` unless `v23_sep=None`) | **no**: one string joined by an internal separator | yes | yes | yes |
| Keeps duplicate GEOB with same description | **yes** (frame list) | **yes**, unless the frames are fully identical (see below) | **no** ([#754](https://github.com/quodlibet/mutagen/issues/754), open) | **unlikely**: GEOBs are keyed `GEOB.<desc>` in a dictionary (not tested) | unknown | unknown | no |
| Keeps unknown ID3 frames | yes (`UnknownFrame`, raw bytes) | yes (`Frame::Binary`) | only when saving in the **same** ID3 version | partly (`ReadAllMetaFrames`) | yes | yes | no, when `replaceId3` is used |

### TagLib (C++)

Repository: [taglib/taglib](https://github.com/taglib/taglib). 1.5k stars, active (2.3, 2.3.1 and 2.3.2 all shipped in 2026).

- **Unknown and DJ frames.** `GEOB` is parsed into `GeneralEncapsulatedObjectFrame`, which keeps encoding, MIME type, filename, description and data and renders them back. Frames TagLib doesn't recognise become `UnknownFrame` with their raw bytes (`taglib/mpeg/id3v2/id3v2framefactory.cpp`). All frames live in an ordered `FrameList`, so duplicates survive.
- **MP4 freeform.** `parseFreeForm` keeps the `mean`/`name` and the `AtomDataType`. UTF-8 values come back as `StringList`, other types as `ByteVectorList` (`taglib/mp4/mp4itemfactory.cpp`). Items are stored in a map, so atom order inside `ilst` can change. The reserved locale field of `data` atoms is not kept.
- **Defaults to watch.** `MPEG::File::save`, `RIFF::WAV::File::save` and `RIFF::AIFF::File::save` all default to `ID3v2::v4` (`mpegfile.h`, `wavfile.h`, `aifffile.h`). The MPEG default also duplicates tags into ID3v1 and strips other tags. When TagLib downgrades to v2.3 it **discards** `ASPI, EQU2, RVA2, SEEK, SIGN, TDRL, TDTG, TMOO, TPRO, TSST` (it keeps `TSOA/TSOT/TSOP` as an iTunes accommodation), so Serato's `RVA2` is lost (`id3v2tag.cpp` `downgradeFrames`). Frames with the tag-alter-preservation flag are dropped on save, as the spec requires.
- **Vorbis comments.** Keys are upper-cased and stored in a sorted map (`ogg/xiphcomment.cpp` `addField`). Ogg's lowercase `serato_markers2` is therefore written back as `SERATO_MARKERS2`, and field order changes. Vorbis keys are case-insensitive by spec, but nobody has verified that Serato accepts the change. The test suite must check this.
- **Known bugs.**
  - [#944](https://github.com/taglib/taglib/issues/944) (open since 2020, no reproduction): "TagLib 1.11.1 corrupting some id3v2 tags in WAV files" written by Serato.
  - [#1442](https://github.com/taglib/taglib/issues/1442) (fixed 2026): one invalid RIFF chunk ID made TagLib skip all later WAV tags. A save after that read would have lost them.
  - [#1327](https://github.com/taglib/taglib/issues/1327): Matroska corruption on save (fixed).
  - 2.3 fixed "writing too many offsets when updating MP4 stco/co64" ([CHANGELOG](https://github.com/taglib/taglib/blob/master/CHANGELOG.md)).
- **Bindings.**
  - [taglib-wasm](https://github.com/CharlesWiltgen/TagLib-Wasm) (MIT wrapper, release 2026-11, small project with 40 stars): runs in Node/Electron and advertises that MP4 freeform atoms keep their exact casing and `mean`.
  - pytaglib for Python.
  - Dart/Flutter would go through FFI. C++ use is direct.

### lofty (Rust)

Repository: [Serial-ATA/lofty-rs](https://github.com/Serial-ATA/lofty-rs). MIT OR Apache-2.0, very active, MSRV 1.89.

- **Duplicate frames.** While reading, every frame is passed through `FrameList::insert`, which replaces an *equal* frame (`id3/v2/read.rs`, `frame/list.rs`). `GeneralEncapsulatedObject` derives `PartialEq` over all of its fields (encoding, MIME type, filename, description, data). So a Serato GEOB and a Mixed In Key GEOB with the same description but different MIME types **are both kept**. Only exact duplicates are merged. `RVA2` equality compares only the identifier, and its channels are kept in a `HashMap`, so a multi-channel RVA2 may be re-serialised in a different order. Unknown frames become `Frame::Binary`.
- **v2.3.** Writing uses ID3v2.4 unless `WriteOptions::use_id3v23(true)` is set. The tag records `original_version()`, but the writer does not choose the version from it automatically. With v2.3 output, lofty discards `ASPI, EQU2, RVA2, SEEK, SIGN, TDEN, TDRL, TDTG, TMOO, TPRO, TSOA, TSOP, TSOT, TSST` (`id3/v2/write/frame.rs`). That loses Serato's `RVA2` and the sort fields that Mp3tag writes into v2.3. To keep a v2.4 file intact, write it as v2.4.
- **Generic API is lossy.** The unreleased changelog fixes "preservation of format-specific items when saving through `Tag`" for Vorbis, APE and RIFF INFO ([CHANGELOG](https://github.com/Serial-ATA/lofty-rs/blob/main/CHANGELOG.md)). Use the concrete types (`MpegFile`/`Id3v2Tag`, `Mp4File`/`Ilst`, `VorbisComments`, `WavFile`) for writes, never the generic `Tag`.
- **Vorbis keys** keep their original case (lookups use `eq_ignore_ascii_case`).
- **Known bugs.**
  - Open:
    - [#685](https://github.com/Serial-ATA/lofty-rs/issues/685): a stray APE footer discards an entire MPEG file.
    - [#703](https://github.com/Serial-ATA/lofty-rs/issues/703): a batch from an automated bug finder, including an IFF chunk bounds bug.
    - [#189](https://github.com/Serial-ATA/lofty-rs/issues/189): not every special ID3 frame is supported natively (GEOB is).
  - Fixed in 2025–26:
    - [#686/#687](https://github.com/Serial-ATA/lofty-rs/issues/686): MP4 chunk offsets not updated when `udta`/`meta` had to be created, corrupting faststart files.
    - [#678](https://github.com/Serial-ATA/lofty-rs/issues/678): double de-unsynchronisation corrupted APIC.
    - [#731](https://github.com/Serial-ATA/lofty-rs/issues/731): `splice` truncation.
    - [#549](https://github.com/Serial-ATA/lofty-rs/issues/549): FLAC corruption.
  - The rate of bug discovery is high, but so is the rate of fixes. The library is pre-1.0 and its API changes between minor versions.
- **Do not use [rust-id3](https://github.com/polyfloyd/rust-id3).** It is archived.

### mutagen (Python)

Repository: [quodlibet/mutagen](https://github.com/quodlibet/mutagen). GPL-2.0-or-later (`pyproject.toml`). The release cadence is slow (1.48.0/1.48.1 in June 2026, 168 open issues).

- **[#754](https://github.com/quodlibet/mutagen/issues/754) (open, 2026-11) describes our exact case.** The reporter writes: "keeps only the **last** `GEOB` frame for each description … Serato's frame comes first in the file, so it is the one mutagen drops. Loading and saving such a file deletes the user's Serato cue and marker data." The `RVA2` `SeratoGain` frame is also dropped as junk. Related open issues: [#662](https://github.com/quodlibet/mutagen/issues/662) and [#490](https://github.com/quodlibet/mutagen/issues/490). The cause is `GEOB.HashKey = GEOB:<desc>` (`id3/_frames.py`).
- **Version changes lose data.** Unknown frames are written back only when `config.v2_version == self._unknown_v2_version` (`id3/_tags.py`). Saving defaults to v2.4. A v2.3 save requires calling `update_to_v23()`, which deletes `RVA2, TSOA, TSOP, TSOT` and other v2.4-only frames. Multi-values are joined with `/` unless `v23_sep=None`.
- **Format gaps.** WAV and AIFF support only the ID3 chunk; RIFF INFO is neither read nor written (`wave.py`). MP4 freeform keeps `dataformat`, and atoms that fail to parse are kept and written back (`_failed_atoms`).
- **Open corruption reports:** [#666](https://github.com/quodlibet/mutagen/issues/666) (MP3s seem corrupted after writing ID3), [#584](https://github.com/quodlibet/mutagen/issues/584) (MP4 video), [#241](https://github.com/quodlibet/mutagen/issues/241) (no atomic save).

### ATL.NET (C#)

Repository: [Zeugma440/atldotnet](https://github.com/Zeugma440/atldotnet). MIT, very active (release 7.23 on 2026-12-03, 9 open issues). The maintainer responds quickly.

- **Serato history.** In 2022 a Serato WAV user lost 5 of 7 Serato GEOB frames when saving with ATL 4.10. This was fixed in 4.12, and the missing RIFF/AIFF odd-size padding byte was fixed in 4.12/4.14 ([#165](https://github.com/Zeugma440/atldotnet/issues/165)). In 2026, ATL rewrote a GEOB's MIME type and dropped its filename; this was fixed in 7.19 ([#392](https://github.com/Zeugma440/atldotnet/issues/392)).
- **Model-based writer.** ATL rebuilds the tag from its model rather than patching it. GEOBs appear as `AdditionalFields["GEOB.<desc>"]`, so duplicates with the same description probably collapse (not tested). Multi-values are one string joined by an internal separator (`Settings.InternalValueSeparator`), not a list. MP4 freeform atoms are written back from a string model (`AudioData/IO/MP4.cs`).
- **Formats.** It covers every format we need, with the broadest RIFF support (INFO, BEXT, iXML, id3).

### TagLibSharp (C#) and node-taglib-sharp (TS)

- **TagLibSharp** ([mono/taglib-sharp](https://github.com/mono/taglib-sharp)): last release 2.3.0 in 2022-07. Open MP4 corruption issues include [#352](https://github.com/mono/taglib-sharp/issues/352) (UnknownBox data corrupted), [#378](https://github.com/mono/taglib-sharp/issues/378) (calling `Save()` twice corrupts M4A), [#376](https://github.com/mono/taglib-sharp/issues/376) (`chpl` corrupted) and [#97](https://github.com/mono/taglib-sharp/issues/97) (adding LIST-INFO corrupts WAV). **Avoid.**
- **node-taglib-sharp** ([benrr101/node-taglib-sharp](https://github.com/benrr101/node-taglib-sharp)): one maintainer, LGPL-2.1. Open issues: [#144](https://github.com/benrr101/node-taglib-sharp/issues/144), where frames in tags of 1 KB or more are not bounded by the tag, so "a save can write the whole file into a new tag", and [#124](https://github.com/benrr101/node-taglib-sharp/issues/124), a corruption error. **Avoid.**

### music-metadata (TS)

Repository: [Borewit/music-metadata](https://github.com/Borewit/music-metadata). MIT, excellent **reader**. It now has a writer, but the README says: "MP3, ADTS AAC and WAV write ID3v2.4. Existing ID3v2.2/2.3 tags require `replaceId3: true`, which discards unspecified ID3v2 fields", and "Replacement preserves audio but discards old ID3 frames without a writable common equivalent." There is no AIFF write. **Read-only for our purposes.** It is still a useful independent second parser in tests.

## Recommendation by stack

| Stack | Library | Notes |
|---|---|---|
| Qt/C++ | **TagLib 2.3.x** | Call `save(..., StripNone, <original version>, DoNotDuplicate)` explicitly. |
| Rust/Tauri | **lofty** | Use concrete tag types. Set `use_id3v23` from `original_version()`. Pin the version and re-run the test suite on every upgrade. TagLib through FFI is a fallback. |
| Electron/TS | **taglib-wasm** (TagLib) for writes, music-metadata for reads if needed | The wasm wrapper is young; vet it with the test suite. A native TagLib Node addon is the fallback. |
| .NET/Avalonia | **ATL.NET** | Verify duplicate-description GEOB handling first. If it fails, report it upstream or use TagLib through P/Invoke. |
| Python | **mutagen**, only if #754 is fixed or worked around | GPL licence. Always save in the original version. |
| Flutter | No credible Dart writer; use TagLib or lofty through FFI (`flutter_rust_bridge`) | |

On safety, TagLib ranks first, then lofty, then ATL.NET, then mutagen. lofty and TagLib are the two credible engines. Every other stack ends up wrapping one of them.

## App-level rules, whatever the library

1. Write ID3 in the version that was read (v2.3 stays v2.3, v2.4 stays v2.4). Never convert between versions as a side effect of an edit, because conversion is where `RVA2` and the sort frames get dropped.
2. Treat DJ data as opaque. Never edit, re-encode or normalise:
   - `GEOB` frames whose description starts with `Serato`
   - `RVA2` frames with identifier `SeratoGain`
   - `----:com.serato.dj:*` atoms
   - `SERATO_*` / `serato_*` Vorbis keys
3. Write to a temporary copy, verify it, then swap it in atomically. Keep a backup until verification passes.
4. After every write, re-read the file and compare a "DJ fingerprint" with the original: an ordered list of (frame ID, description, MIME type, SHA-256 of the payload) for every protected item. If anything differs, roll back and report the error.

## Round-trip test suite

**Corpus.**
- Real files: about 20 of the owner's Serato-analysed tracks, covering each format (mp3 v2.3 and v2.4, m4a AAC and ALAC, aiff, wav, flac). Trim the audio to keep them small, as in atldotnet#165, and keep them out of the public repo if licensing is unclear.
- Synthetic fixtures built byte by byte, as in the mutagen#754 reproduction:
  - duplicate GEOBs with the same description
  - an `RVA2 SeratoGain\0` frame with no channels
  - an ID3 tag of 1 KB or more with space-filled padding (node-taglib-sharp#144)
  - odd-sized RIFF/AIFF chunks
  - a junk RIFF chunk before `id3 ` (taglib#1442)
  - faststart MP4 files with and without existing `udta/meta` (lofty#686)
  - lowercase Ogg `serato_*` keys
  - multi-value `STYLE`/`GENRE` written by Mp3tag (null-separated v2.3 and v2.4, repeated Vorbis keys, repeated MP4 `data` atoms)

**Properties checked for each fixture and each operation** (no-op save, edit title, add a multi-value field, remove a field, add or replace cover art):

1. **DJ payloads are byte-identical.** The DJ fingerprint described above matches before and after. Payloads are extracted by a small independent parser, not the library under test.
2. **Audio is byte-identical.** Hash the MPEG frames, the `mdat` box, FLAC frames, Ogg audio packets, `SSND`, and the WAV `data` chunk.
3. **Untouched fields are unchanged.** Every frame, atom or comment we did not edit is equal after parsing (and byte-equal where the format allows). The ID3 major version is unchanged. No ID3v1 or APE tag appears or disappears.
4. **The edit took effect,** including multi-value fields round-tripping as lists.
5. **Independent readers agree.** ffprobe and music-metadata read the result. A no-op save is idempotent: a second save is byte-identical to the first.
6. **Containers are valid.** RIFF/AIFF chunk sizes are correct and even-padded. MP4 `stco`/`co64` offsets still point at the audio samples.
7. **Manual acceptance (one-off, per format).** Load the edited files in Serato DJ and confirm that cues, loops, beatgrid and overview still appear. This is the only check of what Serato actually accepts, for example after upper-casing the Ogg keys.

Add fuzzing (cargo-fuzz or libFuzzer) of the read-modify-save path on the synthetic corpus as a later hardening step. Run the suite in CI on all three operating systems and on every library upgrade.

## Open questions

- Does ATL.NET keep two GEOBs with the same description? Test this before choosing .NET.
- Does Serato accept upper-cased Vorbis keys in Ogg (TagLib behaviour)? Confirm manually.
- taglib-wasm is a single-maintainer project with few users, so it needs vetting before Electron depends on it.
