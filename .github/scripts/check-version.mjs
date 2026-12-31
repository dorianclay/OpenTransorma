// Checks that the app's version is the same everywhere it's written, and, given a
// tag (`vX.Y.Z`), that the tag names that version. The source of truth is
// `version` in app/src-tauri/tauri.conf.json; see docs/releasing.md.
//
// Usage: node .github/scripts/check-version.mjs [vX.Y.Z]
import { readFileSync } from 'node:fs'

const root = new URL('../../', import.meta.url)
const read = (path) => readFileSync(new URL(path, root), 'utf8')

const version = JSON.parse(read('app/src-tauri/tauri.conf.json')).version
const errors = []

if (!/^\d+\.\d+\.\d+$/.test(version)) {
  errors.push(`app/src-tauri/tauri.conf.json: version "${version}" isn't X.Y.Z`)
}

const others = {
  'app/package.json': JSON.parse(read('app/package.json')).version,
  'app/package-lock.json': JSON.parse(read('app/package-lock.json')).version,
  'app/src-tauri/Cargo.toml': read('app/src-tauri/Cargo.toml').match(/^\[package\][^[]*?^version\s*=\s*"([^"]+)"/m)?.[1],
  'Cargo.lock': read('Cargo.lock').match(/^name = "opentransorma"\nversion = "([^"]+)"/m)?.[1],
  // Home shows this one.
  'crates/opentransorma-core/Cargo.toml': read('crates/opentransorma-core/Cargo.toml').match(
    /^\[package\][^[]*?^version\s*=\s*"([^"]+)"/m,
  )?.[1],
  'Cargo.lock (core)': read('Cargo.lock').match(/^name = "opentransorma-core"\nversion = "([^"]+)"/m)?.[1],
}
for (const [file, found] of Object.entries(others)) {
  if (found !== version) errors.push(`${file}: version is ${found ?? 'missing'}, expected ${version}`)
}

const tag = process.argv[2]
if (tag !== undefined && tag !== `v${version}`) {
  errors.push(`tag ${tag} doesn't match the app version ${version} (expected v${version})`)
}

if (errors.length > 0) {
  console.error(`Version mismatch (source of truth: app/src-tauri/tauri.conf.json):\n- ${errors.join('\n- ')}`)
  process.exit(1)
}
console.log(`Version ${version}${tag ? ` matches tag ${tag}` : ' is consistent'}`)
