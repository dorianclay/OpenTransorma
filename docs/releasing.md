# Releasing

How a release goes out. The why is in the [packaging spec](spec/packaging.md); the pipeline is [`.github/workflows/release.yml`](../.github/workflows/release.yml).

A version tag `vX.Y.Z` builds every bundle into a **draft** GitHub Release: the universal macOS `.dmg` (+ `.app.tar.gz` for the updater), Windows NSIS `-setup.exe` + `.msi`, Linux `.AppImage`, `.deb` and `.rpm`, the updater's signatures and `latest.json`, and `SHA256SUMS.txt`. Nothing reaches users until you publish the draft: installed apps look for updates at `releases/latest/download/latest.json`, and drafts don't count as "latest".

## Checklist

1. **Bump the version.** The source of truth is `version` in [`app/src-tauri/tauri.conf.json`](../app/src-tauri/tauri.conf.json). Keep these in step with it (CI fails otherwise; `node .github/scripts/check-version.mjs` checks locally):
   - `version` in `app/package.json` and `app/package-lock.json`: `cd app && npm version X.Y.Z --no-git-tag-version`
   - `version` in `app/src-tauri/Cargo.toml` and `crates/opentransorma-core/Cargo.toml` (Home shows the core's), and in the core's test in `src/lib.rs`, then `cargo check` to update `Cargo.lock`

   Semantic versioning, staying at 0.x until the v1 spec is built. Merge the bump through a PR like any change.
2. **Tag the merged commit on `main` and push the tag:**

   ```sh
   git switch main && git pull
   git tag -a vX.Y.Z -m "OpenTransorma X.Y.Z"
   git push origin vX.Y.Z
   ```

   The workflow fails straight away if the tag doesn't match the version.

   The draft is titled **OpenTransorma (beta) X.Y.Z** while the version is 0.x, and **OpenTransorma X.Y.Z** from 1.0. Publish it as a full release, not a pre-release: GitHub never counts a pre-release as the latest release, and installed apps look for updates at `releases/latest`.
3. **Wait for the draft.** The Release workflow takes a while (the universal macOS build is the slowest). Its last job checks that every bundle and every `latest.json` platform (`darwin-aarch64`, `darwin-x86_64`, `windows-x86_64`, `linux-x86_64`) made it in, then uploads `SHA256SUMS.txt`. If a build fails, fix it, then re-run the failed jobs: the draft and its assets are reused.
4. **Edit the notes.** The draft's body is [`.github/release-notes.md`](../.github/release-notes.md) (install steps) followed by notes generated from PR titles. Tidy them up.
5. **Manual checks** (spec: [CI and releases](spec/packaging.md#ci-and-releases)), with the draft's downloads:
   - **Real-Windows OneDrive test:** cloud-only files are detected and never downloaded by scanning. CI runners have no OneDrive; see [Scanning](spec/scanning.md).
   - **Real-Windows sleep test:** make a change (play a Song past the Play threshold, or edit a Playlist), then put Windows to sleep within 10 minutes. On waking, the Snapshot in the Root Folder's `.opentransorma/` folder has a newer modified time than before sleeping. Note whether it made it in time; Windows allows the app only about 2 seconds.
   - **macOS first launch on the newest macOS:** install from the `.dmg`, then the README's steps (**Open Anyway**, or `xattr -dr com.apple.quarantine`) still get the app open.
   - **macOS Dock icon while not running:** choose a non-default app icon in Settings, keep OpenTransorma in the Dock, quit: the Dock keeps the chosen icon (the [Dock tile plug-in](spec/packaging.md#the-dock-tile-plug-in-macos)). Choose the default again and quit: the bundle's icon.

   When a check fails, attach the app's log to its issue: **Settings → Diagnostics → Show log file** (see [the log file](spec/packaging.md#the-log-file)).
6. **Publish the draft.**
7. **Update from the previous release on each OS** (macOS, Windows, Linux AppImage). Installed apps only see a release once it's published, so this comes last. With the previous release installed and running, the app shows **Update available · Restart to update** (at startup, or within six hours; restart it to check now). Clicking it downloads, installs and relaunches into the new version; while a Song is playing it waits until playback is paused or stopped. On macOS, record whether a quarantine prompt appears after the update and whether folder access is asked for again (both unverified; see [Signing](spec/packaging.md#macos-unsigned-for-now)) in the release notes or its issue. If updating is broken, fix it and publish the next patch release quickly; installed apps act on whatever the latest published `latest.json` says.

## The first two releases

The pipeline and the updater are untested until two real releases exist. For the first ones:

1. Optionally do a [dry run](#dry-run) first, to catch build problems without a release.
2. `v0.1.0` was built as a draft and never published. Keep the draft until step 4 is done: its bundles are the only older version to update from.
3. Release `v0.2.0`, the first public release, with the checklist above.
4. On each OS, install 0.1.0 from its draft, open it, and update it to 0.2.0 through the prompt, as in step 7. Use a copy of a music folder: 0.1.0 can only open a Library read-only once 0.2.0 has opened it. Record the macOS behaviour: does the updated app open without another **Open Anyway** or quarantine prompt, and is folder access asked for again? Put the findings in [Signing](spec/packaging.md#macos-unsigned-for-now).

## Dry run

Running the **Release** workflow by hand (Actions → Release → Run workflow, on a branch) builds and signs every bundle and keeps them as workflow artifacts, with no release. Use it to test changes to the pipeline.

## Building locally

`bundle.createUpdaterArtifacts` is on, so `npm run tauri build` needs the update key to sign the updater bundles. Without it, skip them:

```sh
npm run tauri build -- --config '{"bundle":{"createUpdaterArtifacts":false}}'
```

The updater is off in development builds (`tauri dev`), so they never check for or install updates.

## The update key

Updates are signed with a dedicated Tauri key, separate from any OS code signing. Installed apps only accept updates signed with it; its public half is `plugins.updater.pubkey` in `tauri.conf.json`.

- The private key and its password are the repository's Actions secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Never commit the key or print it in a workflow.
- **Keep an offline backup** of the key file and its password (a password manager, plus an encrypted copy off the computer). GitHub secrets can't be read back, so the backup is the only copy. **Losing the key means installed apps can never auto-update again**: every user would have to download the next release by hand.
- **Rotating the key** (it leaked, or before it's lost): generate a new one (`npm run tauri signer generate -- -w <path outside the repo>`). Installed apps trust only the old key, so publish one more release **signed with the old key** that carries the new public key in `tauri.conf.json`; then replace both secrets with the new key for every release after it. If the old key is lost, or leaked and must not be used, that bridge release can't be made: users have to download the next release by hand, so say so in its notes.
