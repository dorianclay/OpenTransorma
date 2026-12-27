# Computing a frequency-coloured overview waveform

Research for issue #179, feeding the decision in #185. Question: how can the app compute an
overview waveform of a whole Song, coloured by frequency, and what does it cost in time and
bytes?

Status: research only; nothing here decides when waveforms are computed or where they are
kept. External sources were read on 2026-12-26 at the commits linked. "Measured" means the
benchmark in section 5, on **generated audio only**.

## Summary

- **How others do it:** split the audio into low, mid and high bands, keep one small number
  per band per column, and turn the balance into a colour when drawing. Mixxx uses filters,
  Strawberry's moodbar an FFT. Overviews have 1,000 to 1,920 columns (Serato: about 240).
- **What suits this core:** either method, in about 100 lines. Cost doesn't separate them:
  filters on a mono mix and an FFT are within about 10% of each other in total time.
  `realfft` is already in `Cargo.lock`.
- **Same decode as loudness:** yes. `measure_loudness` already has every sample in hand, and
  Mixxx shares one decode the same way. It adds **0.09 to 0.20 s** per 4-minute Song to a
  pass that takes 0.51 to 0.87 s. A separate decode for the waveform takes **0.23 to 0.66 s**.
- **The loudness pass alone can't cover a Library.** It skips Songs with ReplayGain tags,
  Songs already measured, and Cloud-only Songs. The first two need a decode of their own.
- **Priority matters more than method.** The app runs that pass at macOS background priority,
  where the same work took about 5 to 10 times as long.
- **Size:** 1,440 points (720 CSS px on a 2x display) of 4 bytes is **5,760 bytes a Song, or
  617 MB for 100k Songs** in SQLite. The Library Database would be 7 to 8 times the size
  it is without them, and the whole file is rewritten at every publish.
- **Licences:** this repo is MIT. Mixxx (GPL-2.0-or-later) and Strawberry (GPL-3.0-or-later)
  are for ideas only. The permissively licensed crates that do this are new and little used.

## 1. How others derive the colours

| Tool | Split | Value kept | Overview size |
|---|---|---|---|
| **Mixxx** | 4th-order Bessel filters: low below 600 Hz, mid, high above 4,000 Hz [M1] | Peak per band and overall, per channel, averaged into columns; 8 bits [M2] | 1,920 columns × 2 channels × 4 values = 15,360 bytes before encoding [M1] |
| **Strawberry** (moodbar) | 128-band spectrum, grouped into 24 Bark bands, then thirds [S1] | One RGB value per column, each channel normalised over the Song [S1] | 1,000 columns × 3 bytes [S2] |
| **rekordbox**, colour preview | Unknown; read from its files | 6 bytes a column | 1,200 columns, 7,200 bytes [R1] |
| **rekordbox**, 3-band preview | Unknown; read from its files | Height of mid, high and low | 1,200 columns, 3,600 bytes [R1] |
| **Serato** | Unknown | 16 bytes of "frequency information" a column | about 240 columns [T1] |
| **audiowaveform** | None | Minimum and maximum only [A1] | Set by zoom |
| **wavesurfer.js** | None in the main waveform: one colour or a gradient [W1] | - | - |

The rekordbox and Serato rows come from reverse engineering by other projects, not from the
makers.

**From bands to colour.** Mixxx has three overview styles [M3]:

- **RGB:** each band has a colour; the three are mixed by band level, then scaled so that the
  brightest component is full. Height is the overall peak, so loudness never dims the colour.
- **Filtered:** the three bands are drawn over each other, each at its own height.
- **HSV:** one hue; low and high change its brightness and saturation.

rekordbox's 3-band preview stacks low (dark blue), mid (amber) and high (white) [R1].
Keeping the band levels, not finished colours, allows any of these, and a change of theme,
without decoding again.

**Scaling.** Mixxx stores levels against full scale and stretches the overview to the Song's
peak only when drawing [M3]. Moodbar normalises each band over the Song before storing [S1],
which makes quiet bands visible but loses the balance between bands.

**Keeping them.** Mixxx writes a compressed file per analysis in an `analysis/` folder of its
settings folder, with a version and checksum in its database, and drops results whose version
is outdated [M4][M1]. Strawberry uses a per-device disk cache capped at 60 MB, noted as enough
for 20,000 moodbars [S3].

## 2. What suits this core

| | Filters (IIR) | FFT |
|---|---|---|
| Work per sample | 8 biquads per channel for three 24 dB/octave bands | One 2,048-point FFT every 1,024 samples |
| Dependency | None: a biquad is a few lines, with published formulas [B1] | `realfft`, already in `Cargo.lock` through `rubato` |
| Time resolution | Any | About 23 ms at 44.1 kHz. A 4-minute Song at 1,440 points has 167 ms a point; below about 33 s there are fewer FFT frames than points |
| Changing the bands | Another filter per band | Regroup the bins, at no cost |
| Low band edge | Smooth | 21.5 Hz steps at 44.1 kHz |

Both gave the same picture on generated audio, and pure tones at 60, 600 and 8,000 Hz landed
in the low, mid and high bands.

- **Mono mix or both channels:** a mono mix is cheaper, but sound that is opposite in the two
  channels cancels. In a test with a fully opposite tone, the peak stayed right while all
  three bands read 0, leaving no colour. Filtering both channels avoids it.
- **Number of points:** a Song's length isn't always in the header (`Decoder::duration` is an
  `Option`). Collecting short slices (10 ms here) and reducing them to a fixed count at the
  end needs no length up front.
- **Band edges** are a matter of looks: Mixxx uses 600 and 4,000 Hz [M1]; the two small crates
  in section 4 with crossovers use 200 and 2,000 Hz [C1][C2]. The cost is the same.

## 3. Sharing the loudness decode

`measure_loudness` decodes the whole Song chunk by chunk and gives each chunk to the loudness
meter [O1]. A band analyser can take the same chunk. Mixxx does exactly this: one loop hands
each decoded chunk to the waveform, loudness, key and beat analysers [M5].

What the pass skips, and so what a shared decode misses:

| Songs | Reaches the decode? | Why |
|---|---|---|
| No ReplayGain, not yet measured | Yes | |
| With ReplayGain tags | No | `measure_song` returns before decoding [O2] |
| Already measured | No | Only Songs with no `loudness_lufs` are listed [O2]. This covers every untagged Song in a Library that finished measuring before the feature arrives |
| Cloud-only | No | Left out of the list, and downloads are forbidden on the thread [O2] |
| Any, in a read-only Library | No | The pass doesn't start [O3] |

Stored loudness is cleared when a file's size or modified time changes [O4], which includes
an outside tag edit that leaves the audio alone. `song.audio_key`, a hash of slices of the audio
that skips the tags, survives such edits [O5].

## 4. Code and crates: what may be reused

This repo is **MIT**. Copyright doesn't cover an idea, procedure or method of operation [L1],
so a method can be described and written afresh. This is a reading of the licences, not legal
advice.

| Source | Licence | Use here |
|---|---|---|
| Mixxx | GPL-2.0-or-later [M6] | **Idea only.** Distributing a program that combines its code requires the whole to be under the GPL [L2] |
| Strawberry | GPL-3.0-or-later [S1] | **Idea only**, for the same reason |
| audiowaveform | GPL-3.0 | Idea only, and it has no bands |
| Crate Digger (rekordbox docs) | EPL-2.0 [R2] | Facts about the format only |
| `realfft` 3.5.1 / `rustfft` 6.4.1 | MIT / MIT or Apache-2.0 | Usable, already built |
| `waveform-peaks` 0.1.7 | MIT or Apache-2.0 [C1] | Usable. Low/mid/high RMS beside peaks, but takes `i16`, while our decoder gives `f32`; 218 downloads |
| `soundkit-visuals` 0.14.0 | MIT [C2] | Usable. Three-band peaks, one byte each, 2,048 columns, gentle one-pole filters; 30 downloads |
| `moodbar-analysis` 0.7.1 | MIT or Apache-2.0 [C3] | Usable. FFT and colours for whole mono buffers; 625 downloads |
| `biquad` 0.6.0 | MIT or Apache-2.0 [C4] | Usable; saves only a few lines |

## 5. Measurements

**Machine:** Apple M1 Pro (8 performance and 2 efficiency cores), 16 GB, macOS 26.6.2, on
battery, Low Power Mode off; Rust 1.100.1, release build, the repo's locked crate versions at
`9a7a21f`. The machine was in light use.

**Audio:** one generated 4-minute, 44.1 kHz stereo Song (kick, bass, chords, hats and noise in
15-second sections), encoded with ffmpeg 9.0.1.

**Method:** one thread; the file already in the disk cache; each case run once to warm up,
then 7 times, taking turns. Points: 1,440. Loudness is what the app does (integrated loudness
and true peak).

### Time per Song at normal priority

Median, with minimum to maximum, in ms:

| | MP3 320k | AAC 256k | FLAC | Opus 160k |
|---|---|---|---|---|
| Decode alone | 180 (178-182) | 139 (135-144) | 151 (146-155) | 456 (448-471) |
| Decode + loudness | 551 (549-559) | 510 (508-529) | 527 (516-544) | 864 (854-902) |
| Decode + bands, FFT mono | 276 (272-277) | 234 (230-242) | 241 (239-253) | 560 (553-577) |
| Decode + bands, filters mono | 287 (285-381) | 246 (241-254) | 257 (253-268) | 574 (563-592) |
| Decode + bands, filters stereo | 356 (354-370) | 313 (309-321) | 324 (320-334) | 657 (638-665) |
| All in one, FFT mono | 644 (641-660) | 604 (601-628) | 618 (608-643) | 982 (958-998) |
| All in one, filters mono | 659 (655-666) | 619 (614-640) | 638 (622-656) | 981 (970-1,014) |
| All in one, filters stereo | 733 (719-743) | 684 (679-710) | 707 (689-722) | 1,066 (1,047-1,082) |

- The app's own `measure_loudness` came within about 1% of the benchmark's copy of its loop.
- A second MP3 run gave medians within 2% of the first.
- True peak is the costliest part: without it, MP3 decode + loudness is 372 ms, not 551 ms.

### Time per Song at background priority

The app sets its loudness thread to macOS's background class [O2]. Two runs of 3 repeats;
the median of each, in ms:

| | MP3 320k | FLAC |
|---|---|---|
| Decode alone | 1,322 / 1,248 | 712 / 1,060 |
| Decode + loudness | 3,790 / 3,621 | 3,117 / 3,245 |
| Decode + bands, filters stereo | 3,212 / 3,718 | 2,336 / 2,604 |
| All in one, filters stereo | 6,346 / 5,861 | 4,646 / 5,669 |

These are **noisy** (single MP3 decodes ranged from 1.2 to 3.3 s) and depend on what else the
machine is doing. Treat them as rough sizes.

### 100k Songs of 4 minutes

One thread, running without a pause; multiplied up, not measured:

| | Normal priority (MP3) | Background priority (MP3 and FLAC) |
|---|---|---|
| Loudness alone, as today | 15 h | 87-105 h |
| Waveform **added** to that decode | 3-5 h | 42-71 h (stereo filters) |
| Waveform in a decode of its own | 8-10 h | 65-103 h (stereo filters) |
| Both in one decode | 18-20 h | 129-176 h |

### Bytes

Raw bytes are points × bytes per point. The last two columns were measured with 100,000 rows
of random bytes in a SQLite table of their own, 16-byte key, 4,096-byte pages:

| Points × bytes | Per Song | 100k Songs, raw | SQLite file | Copy, check and sync (3 runs) |
|---|---|---|---|---|
| 720 × 4 (peak, low, mid, high) | 2,880 | 288 MB | 413 MB | 1.0 s |
| 1,200 × 3 (low, mid, high) | 3,600 | 360 MB | 413 MB | 0.9-1.9 s |
| 1,440 × 4 | 5,760 | 576 MB | 617 MB | 1.9-2.6 s |

- 720 CSS px is 1,440 device pixels on a 2x display; 720 points would be drawn two pixels wide.
- Two channels, as in Mixxx, double these sizes.
- The 2,880 and 3,600-byte rows cost the same because one row fills a page.
- `zlib` took the generated Song's 5,760 bytes to about 4,300-4,600. Real music may differ.

## 6. What this means for #185

Facts and trade-offs, not a recommendation:

- **In the Library Database:** it travels between devices, so each Song is analysed once. But
  a Snapshot is a full `VACUUM INTO` copy, checked and synced to disk [O6], published about
  every 10 minutes while there are changes [O5]. The spec measured 47 MB for 50,000 Songs
  [O5], so about 94 MB for 100k; 1,440 × 4 adds 617 MB. A background pass makes changes
  steadily, so a synced Root Folder could upload the whole file again and again meanwhile.
- **In a per-device cache:** no effect on the Snapshot, and it can be rebuilt, as `thumbnails/`
  is [O5]. Each device does its own analysis. Mixxx and Strawberry both do this.
- **On demand:** at normal priority a 4-minute Song took 0.23 to 0.66 s in a decode of its own,
  once its file was cached. That is short enough to prepare the playing Song and the next ones
  in the Queue. Storage then grows only with what is played.
- **Whole Library in the background:** days of running time at the present priority, and not
  complete from the loudness pass alone (section 3).
- **Out of date:** a stored version number allows recomputing after a change of method, as
  Mixxx does. `audio_key` tells an audio change from a tag edit.
- **Cloud-only Songs** can only be analysed once playing has made them local.

## 7. Limits and what couldn't be confirmed

- Generated audio may compress and decode differently from music. Decode times could move
  either way; the cost of the bands and of loudness depends on the number of samples, not on
  the content.
- One Mac only. Windows, Linux, Intel and slower disks weren't measured, nor were 96 kHz or
  24-bit files; higher sample rates should cost in proportion.
- Disk reading isn't in the times, because files were cached. Nor are battery use or sync
  upload time.
- SQLite times come from Python's `sqlite3` on a table with nothing else in it, not from the
  app's own publish.
- How rekordbox and Serato split their bands isn't published.
- Whether the colours look right on real music is for the prototype.

## 8. Repeating the benchmark

`Decoder` is private to the core crate, so the benchmark used a scratch copy of the repo with
a small public wrapper around `Decoder::open` and `next_chunk`, and a new workspace member
depending on the core by path, `ebur128 = "0.1.11"` and `realfft = "3.5.1"`. Timing used
`Instant` around the whole of `run`, opening the file included.

```rust
// RBJ cookbook Butterworth biquad (Q = 1/sqrt 2), transposed direct form II, f32.
fn run(&mut self, x: f32) -> f32 {
    let y = self.b[0] * x + self.z[0];
    self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
    self.z[1] = self.b[2] * x - self.a[1] * y;
    y
}

// Filters: f = [lp200, lp200, hp200, hp200, lp2000, lp2000, hp2000, hp2000], one set per
// channel (stereo) or one for the average of the channels (mono). Per frame:
cell.peak = cell.peak.max(sample.abs()); // over every channel
let low = f[1].run(f[0].run(x));         // borrow split over several lines in practice
let mid = f[5].run(f[4].run(f[3].run(f[2].run(x))));
let high = f[7].run(f[6].run(x));
cell.energy[0] += low * low;             // likewise mid and high
// Every rate / 100 frames: push the cell and start a new one.

// FFT: mono mix, 2048-sample Hann window, hop 1024, realfft f32; a cell's energy is the sum
// of |bin|^2 below 200 Hz (without DC), from 200 to 2000 Hz, and above.

// The loop, as in measure.rs, with either consumer left out for the partial cases:
while let Some((rate, channels)) = decoder.next(&mut buf)? {
    meter.add_frames_f32(&buf)?;         // Mode::I | Mode::TRUE_PEAK
    bands.add(&buf, channels);
    buf.clear();
}

// Then cells to 1,440 points: the highest peak, and sqrt(mean energy) per band. One scale for
// all three bands (the Song's highest band level) keeps their balance; each value is a u8.
```

Encoding: `ffmpeg -i song.wav` with `-c:a libmp3lame -b:a 320k`, `-c:a aac_at -b:a 256k`,
`-c:a flac` or `-c:a libopus -b:a 160k`. Priority: `pthread_set_qos_class_self_np` with
`QOS_CLASS_USER_INITIATED` or `QOS_CLASS_BACKGROUND`.

Storage: insert 100,000 rows of `(16 random bytes, version, random blob)`, then time
`VACUUM INTO`, `PRAGMA quick_check` and `fsync` together.

## Sources

**Mixxx** (commit `8ec8838`)
- [M1] Bands, filters and overview size: [analyzerwaveform.cpp](https://github.com/mixxxdj/mixxx/blob/8ec883803fe6848ca14da39681cda8ebc57e8e13/src/analyzer/analyzerwaveform.cpp#L18-L64)
- [M2] Peaks averaged into columns: [analyzerwaveform.h](https://github.com/mixxxdj/mixxx/blob/8ec883803fe6848ca14da39681cda8ebc57e8e13/src/analyzer/analyzerwaveform.h#L51-L105)
- [M3] Overview colours and scaling: [waveformoverviewrenderer.cpp](https://github.com/mixxxdj/mixxx/blob/8ec883803fe6848ca14da39681cda8ebc57e8e13/src/waveform/renderers/waveformoverviewrenderer.cpp)
- [M4] Storage: [analysisdao.cpp](https://github.com/mixxxdj/mixxx/blob/8ec883803fe6848ca14da39681cda8ebc57e8e13/src/library/dao/analysisdao.cpp)
- [M5] One decode for every analyser: [analyzerthread.cpp](https://github.com/mixxxdj/mixxx/blob/8ec883803fe6848ca14da39681cda8ebc57e8e13/src/analyzer/analyzerthread.cpp#L300-L307)
- [M6] [LICENSE](https://github.com/mixxxdj/mixxx/blob/8ec883803fe6848ca14da39681cda8ebc57e8e13/LICENSE)

**Strawberry** (commit `2bc1a0c`)
- [S1] Bands, normalising and licence header: [moodbarbuilder.cpp](https://github.com/strawberrymusicplayer/strawberry/blob/2bc1a0c9403271bfde380847dfe4634443634fe3/src/moodbar/moodbarbuilder.cpp)
- [S2] 128 bands, 1,000 columns: [moodbarpipeline.cpp](https://github.com/strawberrymusicplayer/strawberry/blob/2bc1a0c9403271bfde380847dfe4634443634fe3/src/moodbar/moodbarpipeline.cpp#L343)
- [S3] Cache: [moodbarloader.cpp](https://github.com/strawberrymusicplayer/strawberry/blob/2bc1a0c9403271bfde380847dfe4634443634fe3/src/moodbar/moodbarloader.cpp#L72-L73)

**Other tools**
- [R1] rekordbox previews: [Crate Digger, anlz.adoc](https://github.com/Deep-Symmetry/crate-digger/blob/7c9d5358d8a3ce663f566380f2dc79ab1393201e/doc/modules/ROOT/pages/anlz.adoc)
- [R2] [Crate Digger LICENSE](https://github.com/Deep-Symmetry/crate-digger/blob/7c9d5358d8a3ce663f566380f2dc79ab1393201e/LICENSE)
- [T1] [serato-tags, Serato Overview](https://github.com/Holzhaus/serato-tags/blob/main/docs/serato_overview.md)
- [A1] [audiowaveform, WaveformGenerator.cpp](https://github.com/bbc/audiowaveform/blob/9edb233cd84c5e3c0669a9ecb55dad56dac5f93f/src/WaveformGenerator.cpp) and [its repository](https://github.com/bbc/audiowaveform) (licence)
- [W1] [wavesurfer.js, renderer-utils.ts](https://github.com/katspaugh/wavesurfer.js/blob/67d821d0fac3655ab94b37d49a611388ebd84977/src/renderer-utils.ts#L282-L299)

**Crates and method** (download counts from crates.io, all time)
- [C1] [waveform-peaks](https://crates.io/crates/waveform-peaks/0.1.7) · [C2] [soundkit-visuals](https://crates.io/crates/soundkit-visuals/0.14.0) · [C3] [moodbar-analysis](https://crates.io/crates/moodbar-analysis/0.7.1) · [C4] [biquad](https://crates.io/crates/biquad/0.6.0) · [realfft](https://crates.io/crates/realfft/3.5.1) · [rustfft](https://crates.io/crates/rustfft/6.4.1)
- [B1] [W3C, Audio EQ Cookbook](https://www.w3.org/TR/audio-eq-cookbook/)

**Licences**
- [L1] [17 U.S.C. § 102(b)](https://www.law.cornell.edu/uscode/text/17/102) (United States)
- [L2] [GNU, GPL FAQ: what does it mean to say a licence is compatible](https://www.gnu.org/licenses/gpl-faq.html#WhatDoesCompatMean)

**This repo** (commit `9a7a21f`)
- [O1] [measure.rs](https://github.com/dorianclay/OpenTransorma/blob/9a7a21f6438a70044b34ea13051ccf6ffbee2b481dfdf51779b81fda7d1d31e5/crates/opentransorma-core/src/playback/measure.rs)
- [O2] [loudness.rs](https://github.com/dorianclay/OpenTransorma/blob/9a7a21f6438a70044b34ea13051ccf6ffbee2b481dfdf51779b81fda7d1d31e5/crates/opentransorma-core/src/loudness.rs)
- [O3] [session.rs, `measure_next`](https://github.com/dorianclay/OpenTransorma/blob/9a7a21f6438a70044b34ea13051ccf6ffbee2b481dfdf51779b81fda7d1d31e5/app/src-tauri/src/session.rs)
- [O4] [scan/mod.rs, `found_at`](https://github.com/dorianclay/OpenTransorma/blob/9a7a21f6438a70044b34ea13051ccf6ffbee2b481dfdf51779b81fda7d1d31e5/crates/opentransorma-core/src/scan/mod.rs#L427)
- [O5] [Library Database spec](https://github.com/dorianclay/OpenTransorma/blob/9a7a21f6438a70044b34ea13051ccf6ffbee2b481dfdf51779b81fda7d1d31e5/docs/spec/library-database.md)
- [O6] [snapshot.rs](https://github.com/dorianclay/OpenTransorma/blob/9a7a21f6438a70044b34ea13051ccf6ffbee2b481dfdf51779b81fda7d1d31e5/crates/opentransorma-core/src/library/snapshot.rs#L188-L246)
