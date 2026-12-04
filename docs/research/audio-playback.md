# Cross-platform audio playback options by stack

Research for issue #2. Researched 2026-12-04. Version numbers, release dates and repo activity come from GitHub/crates.io API queries made that day.

## Question

For each candidate stack, what is the best-supported way to decode and play **mp3, AAC/ALAC (m4a), FLAC, Ogg Vorbis/Opus, WAV, AIFF** on Linux, macOS and Windows? We also need to know about gapless playback, output-device selection, inserting real-time DSP (ReplayGain/normalization, EQ, limiter), licensing, and maturity.

## TL;DR

There are really only **three engine families** that cover every required format on all three OSes. Most UI stacks just wrap one of them:

1. **FFmpeg-based, via libmpv.** It decodes everything, has built-in gapless, ReplayGain, lavfi filters (EQ, limiter, loudnorm) and device selection. It can be used from Rust, Flutter (media_kit), C++/Qt, .NET and Node. The license is LGPLv2.1+ when built with `-Dgpl=false`.
2. **GStreamer.** It's the engine behind Strawberry/Clementine/Quod Libet-class players. Gapless works through `playbin`'s `about-to-finish`, and it has ReplayGain/limiter/EQ elements. LGPL. It works best on Linux, and the Windows/macOS bundles are heavy.
3. **A custom engine on pure decoders plus an output library.** In Rust that's Symphonia + cpal (or rodio). In C it's miniaudio. You get full control and permissive licenses, but you build the gapless queue, DSP chain and some codec gaps yourself.

The built-in web runtimes (Electron/Chromium, Tauri webviews) **cannot cover the format list**. Chromium doesn't decode ALAC and has no AIFF demuxer, and Tauri's three webviews each have different codec sets. So a web-UI stack still needs a native audio engine.

**Shortlist** (details at the end):
1. **Rust/Tauri + Symphonia/cpal custom engine** (with `symphonia-adapter-libopus` for Opus). Best license and the most control. Known gap: no gapless metadata for MP4/m4a in Symphonia.
2. **libmpv as the engine** behind any UI (Rust `libmpv2`, Flutter `media_kit`, Qt, .NET). Fastest path to "everything plays, gapless, ReplayGain, EQ".
3. **Qt/C++ + GStreamer**, the proven desktop music-player architecture (Strawberry). Weaker for agent-friendliness and Windows/macOS packaging.

## Comparison table

Legend: ✅ supported out of the box · ⚠️ possible with extra work or caveats · ❌ not supported

| Stack / engine | mp3 | AAC (m4a) | ALAC | FLAC | Vorbis | Opus | WAV | AIFF | Gapless | Output device select | Real-time DSP insert | License (engine) | Maturity (Dec 2026) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| **Rust: Symphonia + cpal** (or rodio on top) | ✅ Excellent | ✅ AAC-LC "Great" (no HE-AAC) | ✅ Great | ✅ Excellent | ✅ Excellent | ⚠️ not in Symphonia; use `symphonia-adapter-libopus` (libopus, BSD) | ✅ | ✅ Great | ⚠️ Yes for MP3/FLAC/Vorbis/WAV/AIFF/Ogg. **No for MP4 container** (AAC/ALAC in m4a). You build the queue yourself | ✅ cpal enumerates devices per host (WASAPI/CoreAudio/ALSA/JACK) | ✅ you own the sample buffer, so any DSP fits | MPL-2.0 (Symphonia), Apache-2.0 (cpal/rodio) | Symphonia 0.6.1 (Aug 2026), cpal 0.18.2 (Aug 2026), rodio 0.23.0 (Oct 2026). All actively pushed |
| **libmpv (FFmpeg)**, from any stack: Rust `libmpv2`, Flutter `media_kit`, C++/Qt, .NET, Node | ✅ | ✅ (incl. HE-AAC) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ `--gapless-audio` (default `weak`; `yes` keeps the device open) | ✅ `--audio-device`, `audio-device-list` property | ✅ `--af` lavfi chain (equalizer, alimiter, loudnorm, dynaudnorm…), `--replaygain=track/album` + preamp/clip | LGPLv2.1+ if built `-Dgpl=false`, otherwise GPLv2+ | mpv v0.42.0 (Nov 2026), ~38k stars, very active |
| **GStreamer**, from C/C++/Qt, Rust `gstreamer` crate, Python, .NET bindings | ✅ | ✅ via gst-libav (FFmpeg) or fdk-aac | ✅ via gst-libav | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ `playbin` `about-to-finish` signal, set next URI | ✅ sink `device` properties / `GstDeviceMonitor` | ✅ insert elements: `rgvolume`/`rglimiter` (ReplayGain), `equalizer-10bands`, `audiodynamic`, custom elements | LGPL (core and most plugins; "ugly" can contain GPL/patent-encumbered plugins) | Very mature. Used by Strawberry (Qt/C++, GPL-3, ReplayGain + EBU R128 + EQ). Rust crate 0.25.4 (Sep 2026) |
| **miniaudio** (C, single-file; .NET via SoundFlow) | ✅ built in | ❌ (needs custom decoder backend, e.g. FFmpeg) | ❌ (same) | ✅ built in | ⚠️ example decoder backend (libvorbis/stb_vorbis) | ⚠️ example backend (libopus) | ✅ | ⚠️ not a listed built-in | ✅ data-source chaining plays the next source "without any gaps" | ✅ device enumeration + ID in config | ✅ node graph with custom nodes, built-in filters | Public domain / MIT-0 | 0.11.26 (Oct 2026), ~7.7k stars, one main maintainer |
| **Electron / TypeScript**: Chromium media stack (`<audio>`/Web Audio) | ✅ | ✅ (Electron builds FFmpeg with `proprietary_codecs=true`, `ffmpeg_branding="Chrome"`) | ❌ Chromium's default decoder returns false for ALAC | ✅ | ✅ | ✅ | ✅ | ❌ AIFF isn't a Chromium container | ⚠️ `<audio>` is not gapless. Web Audio can schedule buffers sample-accurately, but `decodeAudioData` decodes whole files into memory | ✅ `HTMLMediaElement.setSinkId` / `AudioContext.setSinkId` | ✅ Web Audio nodes (BiquadFilter EQ, DynamicsCompressor, GainNode, AudioWorklet) | Electron MIT. Chromium FFmpeg shipped as a separate shared lib (for LGPL compliance or swap-out) | Electron is very active. **Needs a native engine (libmpv, or a Rust/C++ addon) to cover ALAC/AIFF and get robust gapless** |
| **Tauri webview audio** (WebView2 / WKWebView / WebKitGTK) | ✅ | ⚠️ OS-dependent | ⚠️ | ⚠️ | ⚠️ | ⚠️ | ✅ | ⚠️ | ⚠️ like Electron | ⚠️ | ⚠️ | n/a | Three different engines (Chromium, Apple, GStreamer-backed WebKitGTK). Codec support differs per OS. **Don't use for playback.** Use the Rust backend (row 1 or 2) |
| **Flutter**: `media_kit` (libmpv) | ✅ all of libmpv's formats | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ through mpv properties (`NativePlayer.setProperty`, e.g. `gapless-audio`) | ✅ `setAudioDevice`, `state.audioDevices` | ✅ through mpv `af`/`replaygain` properties | media_kit MIT. libmpv/FFmpeg LGPL. Linux uses the system libmpv | MIT repo, ~1.9k stars, ~355 open issues, pushed Nov 2026. Bus factor is a concern |
| **Flutter**: `just_audio` | ⚠️ desktop is delegated: Windows/Linux via `just_audio_windows` / `just_audio_media_kit`, macOS via AVFoundation | ⚠️ | ⚠️ | ⚠️ | ⚠️ | ⚠️ | ✅ | ⚠️ | ✅ gapless playlists (platform-dependent) | ⚠️ | ⚠️ limited | MIT-style | Last release Jun 2026. On desktop it's effectively a wrapper over media_kit or OS players |
| **Qt/C++**: Qt Multimedia `QMediaPlayer` | ✅ (FFmpeg backend is the default on desktop since Qt 6.5+) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ not offered by `QMediaPlayer` | ✅ `QMediaDevices` / `QAudioDevice` | ⚠️ only by decoding yourself (`QAudioDecoder`) and pushing PCM to `QAudioSink` | LGPLv3 / GPLv2 / commercial | Mature. For a music player, Qt apps use GStreamer or libmpv directly (see Strawberry) |
| **Qt/C++ or plain C++: JUCE** | ✅ (MP3 format behind a flag) | ⚠️ OS decoders only (CoreAudio on macOS, Media Foundation on Windows), none on Linux | ⚠️ same | ✅ | ✅ | ❌ | ✅ | ✅ | ⚠️ DIY | ✅ `AudioDeviceManager` | ✅ excellent DSP module | **AGPLv3 or commercial** | Very mature (9.0.6, Nov 2026), but the license and the Linux AAC/ALAC gap rule it out |
| **.NET / Avalonia**: SoundFlow (miniaudio) + FFmpeg codec extension | ✅ | ✅ via `SoundFlow.Codecs.FFMpeg` | ✅ via FFmpeg ext. | ✅ | ✅ via FFmpeg ext. | ✅ via FFmpeg ext. | ✅ | ⚠️ not confirmed | ⚠️ DIY on miniaudio chaining | ✅ multi-device, runtime switching | ✅ built-in EQ/reverb/etc. Limiter not listed | MIT (+ FFmpeg LGPL) | v1.4.2 (Oct 2026), ~530 stars. **Maintainer on hiatus Jan 2026 to Feb 2027** |
| **.NET**: NAudio 3 | ✅ | ✅ Windows only (Media Foundation) | ⚠️ Windows MF | ✅ via libsndfile | ✅ via libsndfile | ✅ via libsndfile | ✅ | ✅ | ⚠️ DIY | ✅ on Windows | ✅ `ISampleProvider` chain, `NAudio.Effects` | MIT | v3.3.0 (Oct 2026), very active. **No macOS output backend yet** (WIP) |
| **.NET**: LibVLCSharp (libVLC) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ | ⚠️ libVLC is not known for true gapless | ✅ | ⚠️ limited (built-in EQ presets) | LGPL-2.1 | Active (pushed Nov 2026) |
| **.NET / any**: BASS (ManagedBass) | ✅ | ✅ (OS codecs / add-on) | ✅ add-on | ✅ add-on | ✅ | ✅ add-on | ✅ | ✅ | ✅ (mixer) | ✅ | ✅ DSP callbacks, FX add-on | **Proprietary**: free only for non-commercial use, closed source | Mature but **incompatible with an open-source-first project** |

## Per-stack notes

### Rust (Tauri UI or a native Rust UI)
- **Symphonia** is pure, safe Rust with MPL-2.0 decoders. Its README status table rates MP3, FLAC, Vorbis, PCM/WAV "Excellent", and AAC-LC, ALAC, AIFF, ISO/MP4 "Great". **Opus, HE-AAC and WavPack are listed but not implemented**, and AAC/ALAC/mp3 are not default features (enable `all` or specific flags). Gapless needs both demuxer and decoder support, and the **ISO/MP4 demuxer has `Gapless: No`**, so gapless m4a (iTunSMPB/edit lists) is a gap you'd patch or work around. Source: [Symphonia README](https://github.com/pdeljanov/Symphonia).
- **Opus**: [`symphonia-adapter-libopus`](https://github.com/aschey/symphonia-adapters) 0.3.0 (May 2026) plugs libopus (BSD) into Symphonia's codec registry.
- **Output**: [cpal](https://github.com/RustAudio/cpal) (Apache-2.0, 0.18.2) gives device enumeration and a callback stream on WASAPI/CoreAudio/ALSA/JACK. [rodio](https://github.com/RustAudio/rodio) (0.23.0) adds a playback queue on top. For a serious player you'd write your own engine on cpal: decoder thread, then ring buffer, then DSP (ReplayGain gain, biquad EQ, look-ahead limiter), then the cpal callback. That gives full control over gapless and crossfade.
- **Alternatives in Rust**: [`libmpv2`](https://crates.io/crates/libmpv2) 7.0.1 (Nov 2026) or [`gstreamer`](https://crates.io/crates/gstreamer) 0.25.4 (Sep 2026) if you'd rather not own decoding.
- **Tauri webviews** shouldn't play audio themselves. WebView2 is Chromium, macOS uses WKWebView, and Linux uses WebKitGTK, whose media goes through GStreamer. You'd get three different codec matrices.

### Electron / TypeScript
- Electron builds Chromium's FFmpeg with `proprietary_codecs = true` and `ffmpeg_branding = "Chrome"`, so AAC and MP3 work. It ships FFmpeg as a shared library "to facilitate users who don't want to ship proprietary codecs … or who have an LGPL requirement". Sources: [`build/args/all.gn`](https://github.com/electron/electron/blob/main/build/args/all.gn), [`build/args/release.gn`](https://github.com/electron/electron/blob/main/build/args/release.gn).
- Chromium's `IsDefaultDecoderSupportedAudioType` returns **false for ALAC**. Supported codecs are FLAC, MP3, Opus, Vorbis, PCM variants and AAC (proprietary builds). Containers listed are WAV, Ogg, WebM, MP4, Matroska, with **no AIFF**. Sources: [`media/base/supported_types.cc`](https://source.chromium.org/chromium/chromium/src/+/main:media/base/supported_types.cc), [chromium.org audio/video](https://www.chromium.org/audio-video/).
- So Electron needs a native engine anyway: libmpv as a child process over JSON IPC, a Node native addon, or a Rust sidecar. At that point you are effectively doing row 1 or 2 plus Electron's footprint.

### Flutter
- [media_kit](https://github.com/media-kit/media-kit) wraps libmpv via dart:ffi. It has an audio-only libs package (`media_kit_libs_audio`), `setAudioDevice` with device lists, and raw mpv property access (`NativePlayer.setProperty`), which unlocks `gapless-audio`, `af`, `replaygain`. On Linux it uses the system libmpv.
- [just_audio](https://github.com/ryanheise/just_audio) supports gapless playlists, but its Windows/Linux support is delegated to `just_audio_windows` or `just_audio_media_kit`. On desktop it adds little over media_kit.

### Qt / C++
- Qt Multimedia uses FFmpeg as the default backend on desktop. GStreamer is now recommended only for embedded. It's LGPLv3/GPLv2/commercial. Source: [Qt Multimedia docs](https://doc.qt.io/qt-6/qtmultimedia-index.html). `QMediaPlayer` has no gapless queue, so real players skip it.
- **Strawberry** (Qt + GStreamer, GPL-3) is the reference architecture. It has ReplayGain + EBU R128 (libebur128), an equalizer and an analyzer, and it needs GStreamer base/good (+ bad/ugly/libav) plugins. Source: [Strawberry README](https://github.com/strawberrymusicplayer/strawberry).
- **JUCE** is AGPLv3 or commercial, per its [LICENSE.md](https://github.com/juce-framework/JUCE/blob/master/LICENSE.md). It has no AAC/ALAC decoder on Linux and no Opus.

### .NET / Avalonia
- No single library is mature on all three OSes for this format list. [NAudio 3](https://github.com/naudio/NAudio) is MIT and very active, but its README says "there is no macOS (CoreAudio) backend yet", and AAC comes via Windows Media Foundation. [SoundFlow](https://github.com/LSXPrime/SoundFlow) (miniaudio + FFmpeg extension, MIT) covers the formats, but its maintainer is on hiatus until Feb 2027. LibVLCSharp is solid but weak on gapless and DSP. BASS is proprietary.
- A realistic .NET path is libmpv via P/Invoke, which is the same engine as row 2.

## Cross-cutting: gapless, ReplayGain, DSP

- **Gapless** needs two things. (a) The decoder/demuxer must trim encoder delay and padding (LAME/Xing header for MP3, iTunSMPB or edit lists for m4a, Ogg granule positions). (b) The output must stay open across tracks. FFmpeg/mpv and GStreamer handle both. Symphonia handles (a) except for MP4, and you write (b).
- **ReplayGain** is mostly a gain stage plus clipping prevention. mpv has `--replaygain`, `--replaygain-preamp`, `--replaygain-clip`, and GStreamer has `rgvolume` + `rglimiter`. In a custom engine it's a few lines once you can read tags. *Computing* gains for 100k tracks is a separate job (libebur128 / `ebur128` crate) that runs in the scanner, not the playback path.
- **EQ / limiter**: mpv exposes the FFmpeg lavfi filter graph (`equalizer`, `firequalizer`, `alimiter`, `loudnorm`, `dynaudnorm`). GStreamer exposes elements. Custom engines can use biquads (e.g. the `biquad` crate) and a look-ahead limiter.

## Licensing

- **MP3**: the Fraunhofer/Technicolor licensing program ended in April 2017. Patents are expired, and decoding is unencumbered.
- **AAC**: still licensed through Via LA's AAC patent pool. Decoders shipped in end-user products are in scope. OS decoders (Windows Media Foundation, Apple AudioToolbox) are covered by the OS vendor. On Linux there's no OS decoder, so the app (or the distro's FFmpeg) carries it. Open-source players (mpv, VLC, Strawberry via gst-libav) ship FFmpeg's native AAC decoder in practice. This is a project risk decision, not legal advice. **Don't use `fdk-aac`** with GPL code: its license is not GPL-compatible, and it's unnecessary for decoding.
- **ALAC, FLAC, Vorbis, Opus, WAV, AIFF**: royalty-free (Apple open-sourced ALAC under Apache-2.0 in 2011).
- **Library licenses**: Symphonia MPL-2.0 (file-level copyleft, fine for any app license), cpal/rodio Apache-2.0, miniaudio public domain/MIT-0, libmpv LGPLv2.1+ (only if built `-Dgpl=false`), FFmpeg LGPL (GPL if built with `--enable-gpl`), GStreamer LGPL, Qt LGPLv3, JUCE AGPLv3/commercial, BASS proprietary. The LGPL options need dynamic linking (or relinkable objects) and source offers. That's routine for a GPL/MIT app, but it affects how macOS/Windows bundles are built.

## Shortlist

1. **Rust (Tauri or native UI) + Symphonia + cpal, custom engine.** This is the best fit for the project's goals: permissive/weak-copyleft licenses, one language for scanner and player, safe code, good docs (docs.rs) for agents, and full control over gapless/crossfade/DSP. It costs real engine work (queue, ring buffer, DSP chain). The m4a gap needs closing, either by parsing iTunSMPB/edit lists ourselves or by contributing to `symphonia-format-isomp4`. Opus comes from the libopus adapter. **Escape hatch**: swap in `libmpv2` behind the same `Player` trait if the custom engine stalls.
2. **libmpv as the engine, from any UI stack** (Rust `libmpv2`, Flutter `media_kit`, C++/Qt, .NET P/Invoke). It's the lowest-effort way to tick every box today: all formats, gapless, ReplayGain, device selection, EQ/limiter via lavfi. The costs are LGPL dynamic linking, bundling libmpv + FFmpeg (tens of MB) on Windows/macOS, a system dependency on Linux, and DSP tied to FFmpeg filter strings instead of our own code. This also makes **Flutter + media_kit** a credible full-stack option.
3. **Qt/C++ + GStreamer.** Proven by Strawberry for exactly this app category (100k-track libraries, gapless, ReplayGain, EQ). But C++ and the GStreamer pipeline model are less agent-friendly, and bundling GStreamer on Windows/macOS is the heaviest of the three.

Ruled out as the *primary* engine: Electron's Chromium media stack (no ALAC/AIFF, `<audio>` not gapless), Tauri webview audio (codec set differs per OS), Qt `QMediaPlayer` (no gapless), JUCE (AGPL/commercial, no Linux AAC), NAudio (no macOS output), SoundFlow (maintainer hiatus), BASS (proprietary).

## Sources

- Symphonia README (status tables): https://github.com/pdeljanov/Symphonia
- symphonia-adapter-libopus: https://github.com/aschey/symphonia-adapters
- cpal: https://github.com/RustAudio/cpal · rodio: https://github.com/RustAudio/rodio
- mpv manual source (`--gapless-audio`, `--replaygain`, `--audio-device`): https://github.com/mpv-player/mpv/blob/master/DOCS/man/options.rst
- mpv licensing: https://github.com/mpv-player/mpv/blob/master/Copyright
- miniaudio manual: https://miniaud.io/docs/manual/index.html
- Electron FFmpeg build args: https://github.com/electron/electron/blob/main/build/args/all.gn, https://github.com/electron/electron/blob/main/build/args/release.gn
- Chromium supported types: https://source.chromium.org/chromium/chromium/src/+/main:media/base/supported_types.cc · https://www.chromium.org/audio-video/
- Qt Multimedia: https://doc.qt.io/qt-6/qtmultimedia-index.html
- media_kit: https://github.com/media-kit/media-kit · just_audio: https://github.com/ryanheise/just_audio
- Strawberry: https://github.com/strawberrymusicplayer/strawberry
- JUCE license: https://github.com/juce-framework/JUCE/blob/master/LICENSE.md
- NAudio: https://github.com/naudio/NAudio · SoundFlow: https://github.com/LSXPrime/SoundFlow · LibVLCSharp: https://github.com/videolan/libvlcsharp
- GStreamer: https://gstreamer.freedesktop.org/documentation/ (playbin `about-to-finish`; replaygain plugin `rgvolume`/`rglimiter`; `equalizer`)
- Via LA AAC licensing: https://www.via-la.com/licensing-programs/aac/

Unverified in this pass (from background knowledge, not re-checked against primary docs): the GStreamer element names, the Web Audio `setSinkId` API, JUCE's per-OS format list, BASS licence terms, the libVLC gapless behaviour, and the Via LA program status.
