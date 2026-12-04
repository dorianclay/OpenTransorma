# Development

## Layout

- `crates/opentransorma-core/`: the UI-agnostic core. It must never depend on Tauri; CI checks this.
- `app/`: the React + TypeScript (Vite) frontend.
- `app/src-tauri/`: the thin Tauri v2 shell over the core.
- `docs/spec/`: the v1 spec; `docs/adr/`: decisions; `GLOSSARY.md`: vocabulary.

## Toolchain

- Rust: stable, pinned by `rust-toolchain.toml`.
- Node: 24 LTS, pinned in `app/package.json` (Volta reads it; `actions/setup-node` too).
- Linux also needs `libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf libasound2-dev`.

## Common commands

```sh
cd app && npm ci            # frontend dependencies
npm run tauri dev           # run the app with hot reload (from app/)
npm run lint && npm run typecheck && npm test   # frontend checks (from app/)
cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```
