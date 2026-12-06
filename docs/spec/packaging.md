# Packaging, signing and updates

Spec for v1. Stack: [ADR 0001](../adr/0001-rust-core-tauri-react.md). Prices and programme terms below were noted in Dec 2026; re-check them before acting.

## Targets

| OS | Architectures | Minimum | Bundles |
|---|---|---|---|
| macOS | Universal (Apple Silicon + Intel) | macOS 12 | `.dmg` (+ `.app.tar.gz` for the updater) |
| Windows | x64 | Windows 10 1809+, Windows 11 (WebView2) | NSIS `.exe` installer (+ `.msi`) |
| Linux | x86_64 | WebKitGTK 4.1 (Ubuntu 22.04+, Fedora 38+, equivalents) | `.AppImage`, `.deb`, `.rpm` |

**Later work:** Windows ARM64 and Linux aarch64 builds (cheap to add on GitHub's ARM runners), and Flatpak/Flathub, which needs portal-based access to any Root Folder and testing of audio-device access in the sandbox.

## Signing

### macOS: unsigned for now

- **No Apple Developer Program.** Builds are **ad-hoc signed** (`signingIdentity: "-"`, which Apple Silicon requires to run at all) and are **not notarized**.
- **First launch:** the README and every release note include the steps: open the app once, then **System Settings → Privacy & Security → Open Anyway**. Alternatively run `xattr -dr com.apple.quarantine /Applications/OpenTransorma.app`.
- **Known consequences:**
  - macOS ties a granted folder permission (Music, Documents, OneDrive/iCloud folders) to the app's signature. An ad-hoc signature changes with every build, so **the permission may be asked for again after each update**.
  - Whether Tauri's updater replaces an unsigned `.app` cleanly, with no new quarantine prompt, is **unverified**. Check it on the first two releases.
- **Revisit** the Apple Developer Program (about $99/yr) if either consequence becomes a real pain for users.

### The Dock tile plug-in (macOS)

The app bundle carries a Dock tile plug-in (#157) that shows the chosen app icon on a kept-in-Dock OpenTransorma while the app isn't running; how it works is in the [spec](README.md) (App icon).

- **Source:** `app/src-tauri/docktile/` (Objective-C and the plug-in's Info.plist template).
- **Built by `app/src-tauri/build.rs`**, only for macOS targets: `xcrun clang -bundle -fobjc-arc -arch arm64 -arch x86_64 -framework AppKit` into `app/src-tauri/gen/docktile/OpenTransormaDockTile.docktileplugin` (git-ignored), with its Info.plist checked by `plutil -lint`. It is universal whatever the Rust target, so the universal release build (`--target universal-apple-darwin`) and a plain build bundle the same plug-in. Windows and Linux builds skip it. It is rebuilt when its sources change or the built bundle is missing.
- **Bundled** by `bundle.macOS.files` in `tauri.conf.json` into `Contents/PlugIns/`; `app/src-tauri/Info.plist` (merged into the app's by Tauri) adds `NSDockTilePlugIn = OpenTransormaDockTile.docktileplugin`.
- **Signed:** `build.rs` ad-hoc signs the plug-in (`codesign --sign -`), because Tauri's bundler signs the app and its binaries but not what `bundle.macOS.files` adds. The app's own ad-hoc signature then seals the signed plug-in, and `codesign --verify --deep --strict` passes on the built `.app`. With a Developer ID later, sign the plug-in with the same identity.
- **Needs** Xcode or the Command Line Tools (`xcrun clang`, `codesign`, `plutil`), as any Tauri macOS build does; GitHub's macOS runners have them.

### Windows

1. Apply to **SignPath Foundation**, which signs open-source projects for free after approval.
2. Until it's approved, ship **unsigned**. Users see a SmartScreen "Windows protected your PC" warning, and the release notes explain **More info → Run anyway**.
3. Paid fallback: **Azure Artifact Signing** (formerly Trusted Signing), subject to its eligibility rules.

### Linux

Packages are unsigned in v1. Each GitHub Release publishes SHA-256 checksums.

Publishing the Snapshot before the computer sleeps uses systemd-logind's `PrepareForSleep` signal and a delay inhibitor, over the system D-Bus. On a system without logind (or without a system bus) the app logs a warning and relies on its 10-minute publish timer and publishing on quit.

## The log file

Every build, installed ones included, keeps a log file (#168, `app/src-tauri/src/diagnostics.rs`), so a tester has something to attach to a problem report.

- **Where:** the OS's log folder for the app (Tauri's `app_log_dir`): `~/Library/Logs/io.github.dorianclay.opentransorma` on macOS, `%LOCALAPPDATA%\io.github.dorianclay.opentransorma\logs` on Windows, `~/.local/share/io.github.dorianclay.opentransorma/logs` on Linux. The file is `opentransorma.log`; development builds also print to the terminal.
- **Size:** a file grows to about 2 MB, then a new one starts; the current file and up to four older ones (`opentransorma_<date>.log`) are kept, about 10 MB at most.
- **Levels:** Info and above from the app's own crates (`opentransorma_core`, `opentransorma_app_lib`), Warn and above from the libraries it uses, and only errors from the audio and tag readers (`symphonia*`, `lofty`), which warn about harmless quirks in nearly every file. Timestamps are local time (UTC where the OS won't say the offset, as on Linux once threads are running). The first line names the app version and OS.
- **Panics** are logged (message, file and line, thread) by a panic hook before the default hook runs.
- **No personal library details at Info and above:** no Song or file names, Tag values, full paths into the Library, other devices' names or lookup service responses; those lines are at Debug, which isn't written. Errors from the Library's own files (the Snapshot, the lease) can name the Root Folder. Credentials are never logged.
- **Settings → Diagnostics:** the log folder's path (selectable, to copy) and **Show log file**, which selects the log in Finder (`open -R`) or Explorer (`explorer /select,`), or opens the folder (Linux: `xdg-open`, or before a log exists).

## Updates

- **Mechanism:** the Tauri updater plugin, reading `latest.json` from **GitHub Releases**. Covers macOS, Windows and AppImage. `.deb` and `.rpm` update through the system's package manager instead.
- **Update signing key:** a dedicated Tauri key, separate from OS code signing. It's stored as a CI secret **plus an offline backup**, because losing it means installed apps can never auto-update again.
- **The prompt:** a quiet **"Update available · Restart to update"** that the user acts on. The app never installs silently and never restarts during playback.
- **Channels:** stable only in v1.

## CI and releases

- **On every PR:** GitHub Actions builds and tests on macOS, Windows and **Ubuntu 22.04** (so builds work on older Linux systems), including the DJ Data round-trip suite.
- **On a version tag** (`vX.Y.Z`): `tauri-action` builds and signs every bundle and generates `latest.json` into a **draft** GitHub Release, which the maintainer publishes by hand.
- **Manual checklist before each release:**
  - **Real-Windows OneDrive test:** cloud-only files are detected and never downloaded by scanning. CI runners have no OneDrive; see [Scanning](scanning.md).
  - The macOS first-launch steps still work on the newest macOS.
  - A kept-in-Dock OpenTransorma shows the chosen (non-default) app icon after quitting (the [Dock tile plug-in](#the-dock-tile-plug-in-macos)).
  - **Real-Windows sleep test:** with unpublished changes, putting Windows to sleep publishes the Snapshot first. Windows allows a suspend callback only about 2 seconds, so a slow Root Folder may lose the race; that is acceptable (the timer and quit still publish) but worth knowing.
  - The update from the previous release installs cleanly on each OS.

## Versions

- **Semantic versioning.** The app stays at **0.x** until the v1 spec is fully built. Tags are `vX.Y.Z`, and release notes are generated from PR titles.
- **No fixed schedule:** releases go out when they're ready.
- The app version is **independent** of the Library Database's schema version (`user_version` and its migrations).
