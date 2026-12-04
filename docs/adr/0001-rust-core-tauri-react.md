# Rust core, Tauri v2 shell, React UI

OpenTransorma is a Rust workspace. A UI-agnostic **core** crate owns everything below the UI: the Library Database, scanning, Tags, content hashing, search and the audio engine. A thin **Tauri v2** app wraps that crate with a **React + TypeScript (Vite)** frontend, and users download and install the result on Linux, macOS and Windows. We chose Rust because it is the only language where permissive, well-maintained libraries line up for every hard part (audio decoding and output, safe tag writing, embedded SQL with full-text search). We chose Tauri over Electron because it bundles small and keeps one native runtime. We chose React because the project is built mostly with agents, and React is where they are strongest.

## Implied choices

- **Audio:** our own engine, built on Symphonia (decoding, plus `symphonia-adapter-libopus` for Opus) and cpal (output), behind a `Player` trait. We own gapless playback, ReplayGain/normalization, EQ and the limiter. Known v1 work: gapless m4a, which Symphonia's MP4 reader lacks; we will parse `iTunSMPB`/edit lists or contribute the fix upstream. Fallback: `libmpv2` behind the same trait. Audio never plays through the webview.
- **Tags:** lofty, written only through its format-specific types (never the generic `Tag`), always in the ID3 version that was read. The version is pinned, and every upgrade must pass the DJ Data round-trip suite. Fallback: TagLib via FFI. The app-level write guard applies regardless of library: write to a temporary copy, verify the DJ Data fingerprint, swap the copy in atomically, and roll back on any difference.
- **Database and search:** SQLite via `rusqlite` (`bundled`). Search uses FTS5 (`unicode61 remove_diacritics 2`, prefix indexes, bm25 field weights) with the app folding letters like Ø→o itself. Typos are handled by a "did you mean" fallback in v1, with Tantivy as the upgrade path. File paths are excluded from global search; the Files view filters them.
- **AAC on Linux:** Symphonia's AAC decoder ships in every build, including Linux, which has no OS-provided decoder. That matches common open-source player practice, and we accept the patent-pool risk knowingly. This is a project risk decision, not legal advice.

## Considered options

- **Qt/C++ + GStreamer or TagLib:** proven for exactly this kind of app (Strawberry), and TagLib is the safest tag writer. Rejected because it is less agent-friendly and the heaviest to bundle on macOS and Windows.
- **libmpv as the engine from day one:** fastest path to complete playback. Rejected as the default because of LGPL dynamic linking, tens of MB of FFmpeg to bundle, and DSP expressed as FFmpeg filter strings. It stays the fallback.
- **Electron:** it can't play ALAC or AIFF and its `<audio>` element isn't gapless, so it would need a native engine anyway, on top of 100 MB+ of Chromium.
- **Native Rust UI (Slint, Iced, Dioxus native):** one language, but younger toolkits, and the artwork-heavy layout we chose is easier in HTML/CSS.

## Consequences

- On Linux the UI renders in WebKitGTK, so the UI must be tested on all three engines (WebView2, WKWebView, WebKitGTK).
- Long lists must render only the visible rows (e.g. TanStack Virtual) to stay smooth at 100k Songs.
