# Development

## Layout

- `crates/opentransorma-core/`: the UI-agnostic core. It must never depend on Tauri; CI checks this.
- `app/`: the React + TypeScript (Vite) frontend.
- `app/src-tauri/`: the thin Tauri v2 shell over the core.
- `docs/spec/`: the v1 spec; `docs/adr/`: decisions; `GLOSSARY.md`: vocabulary.

## Toolchain

- Rust: pinned to an exact stable release in `rust-toolchain.toml`. To move to a new release, change the version there in its own PR; CI then shows any new lints. There is no separate minimum Rust version (`rust-version`): the pinned release is the only one we build with.
- Node: 24 LTS, pinned in `app/package.json` (Volta reads it; `actions/setup-node` too).
- Linux also needs `libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf libasound2-dev`.
- CMake and a C compiler, on every OS: the core builds libopus from source for Opus playback (`symphonia-adapter-libopus`, bundled). GitHub's runners have both preinstalled.

## Audio test fixtures

`crates/opentransorma-core/tests/fixtures/audio/` holds half a second of a generated sine tone in every format the player must decode. `make.sh` there regenerates them with ffmpeg. The `gapless-*` pairs are one second of a sine split into two Songs per format, for testing gapless playback; the `gapless-itunes-*` pair (AAC with `iTunSMPB`) needs macOS's `afconvert`, and `make.sh` skips it elsewhere. Never add real music. Player tests run against a fake output device, so they need no sound card.

## Common commands

```sh
cd app && npm ci            # frontend dependencies
npm run tauri dev           # run the app with hot reload (from app/)
npm run lint && npm run typecheck && npm test   # frontend checks (from app/)
cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

## Releases

Version tags build every bundle into a draft GitHub Release. The checklist, the version source of truth, the update key and local `tauri build` notes are in [Releasing](releasing.md).
