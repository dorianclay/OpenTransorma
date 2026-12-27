# Post-v1 fit check

Do the v1 decisions leave room for each later feature without a costly redesign? Each verdict below cites the spec that makes room for the feature. The hooks it asks for (H1, H2) are built into v1; the warning (W1) binds the future feature.

| Later feature | Verdict | Why it fits |
|---|---|---|
| **Extended artwork** (leaflets, booklets, back covers) | Fits (H2) | `artwork` has `kind`, `ord` and `media_type`; thumbnails are cached in app-data ([Library Database](library-database.md)) |
| **EQ / limiter UI and presets** | Fits | DSP chain gain → EQ → limiter, with per-device settings ([Queue and playback](queue-and-playback.md)) |
| **Moving / renaming files** (file tree, or from Tags) | Fits (W1) | Paths are relative to the Root Folder; a move made by the app updates `rel_path` directly, and the scanner re-matches moves made outside it ([Scanning](scanning.md)) |
| **Multi-library UI** | Fits (H1) | `library_id`, the per-device `libraries.json`, one Snapshot per Library |
| **Ratings / favourites** | Fits | A new column is a cheap migration. Decide with the feature whether ratings live in Tags (`POPM`, rating atoms) or the Library Database; the cloud-download and DJ Data costs of tag writes argue for the database |
| **Last.fm scrobbling** | Fits | Plays have UUIDs, copies of the names at play time, and per-device event logs. The scrobble queue is "events not yet submitted", tracked per device. Spec: [Last.fm](lastfm.md) |
| **Two-tier Queue + recommended Songs** | Fits | Queue entries record their origin. Recommendations can draw on Listening History, Facets and Recordings |
| **Several Root Folders per Library** | Fits | The `root_folder` table exists and paths are (Root Folder, relative path). The Snapshot lives in the first Root Folder; that folder going offline (e.g. an external drive) needs handling then |
| **Smart playlists** | Fits | `playlist.kind` (`smart` + `rules`), with rules evaluated as queries over `song`, `tag`, `song_facet` and `play` ([Playlists](playlists.md)) |
| **Opt-in two-way `.m3u` sync** | Fits | Imported Playlists record `source = imported:<rel_path>`. Conflict rules get decided with the feature |
| **Writing ReplayGain tags · editing lyrics · crossfade** | Fits | They reuse the write guard ([Tag editing](tag-editing.md)) and the engine's per-Song transitions |
| **Windows ARM64 / Linux aarch64 / Flatpak** | Fits | Packaging targets ([Packaging](packaging.md)). Flatpak needs portal access to Root Folders |

## Hooks built into v1

- **H1: every core API call names its Library.** The Rust core takes an explicit Library handle on every call and has no global "current Library". v1 still opens one Library at a time.
- **H2: artwork can be a PDF.** `artwork.media_type` is `image/*` or `application/pdf`, so scanned booklets can be shown later without a migration.

## Warning the future feature must honour

- **W1: moving or renaming files.** The feature must:
  - **warn before moving or renaming files that carry DJ Data.** Serato and other DJ software find tracks by absolute path, so a move breaks their crates and cue links.
  - **warn that OneDrive downloads cloud-only files** when they are renamed or moved locally (measured; iCloud does not).
