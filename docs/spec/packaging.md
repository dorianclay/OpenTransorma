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

### Windows

1. Apply to **SignPath Foundation**, which signs open-source projects for free after approval.
2. Until it's approved, ship **unsigned**. Users see a SmartScreen "Windows protected your PC" warning, and the release notes explain **More info → Run anyway**.
3. Paid fallback: **Azure Artifact Signing** (formerly Trusted Signing), subject to its eligibility rules.

### Linux

Packages are unsigned in v1. Each GitHub Release publishes SHA-256 checksums.

Publishing the Snapshot before the computer sleeps uses systemd-logind's `PrepareForSleep` signal and a delay inhibitor, over the system D-Bus. On a system without logind (or without a system bus) the app logs a warning and relies on its 10-minute publish timer and publishing on quit.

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
  - **Real-Windows sleep test:** with unpublished changes, putting Windows to sleep publishes the Snapshot first. Windows allows a suspend callback only about 2 seconds, so a slow Root Folder may lose the race; that is acceptable (the timer and quit still publish) but worth knowing.
  - The update from the previous release installs cleanly on each OS.

## Versions

- **Semantic versioning.** The app stays at **0.x** until the v1 spec is fully built. Tags are `vX.Y.Z`, and release notes are generated from PR titles.
- **No fixed schedule:** releases go out when they're ready.
- The app version is **independent** of the Library Database's schema version (`user_version` and its migrations).
