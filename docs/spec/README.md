# OpenTransorma v1 spec

Ready to be broken into build issues. Vocabulary is in [`GLOSSARY.md`](../../GLOSSARY.md), and decisions that are hard to reverse are in [`docs/adr/`](../adr/). The decision trail is the [wayfinder map](https://github.com/dorianclay/OpenTransorma/issues/1).

## Sections

- **[Library Database](library-database.md):** storage, Snapshot and lease, schema, versioning.
- **[Scanning and change detection](scanning.md):** first scan, cloud-only files, staying in step, matching moved files, playlist import.
- **[Search](search.md):** what is searched, folding, queries and ranking, "did you mean", keeping the index up to date.
- **[Tag editing](tag-editing.md):** what can be edited, where editing happens, multi-value fields, the write guard.
- **[Queue and playback](queue-and-playback.md):** the Queue, shuffle and repeat, gapless playback, normalization, what counts as a Play.
- **[Playlists and Playlist folders](playlists.md)**
- **[Browse views and entity pages](browse.md)**
- **[Housekeeping Crate](housekeeping-crate.md)**
- **[Looking up missing Tags and covers online](metadata-lookup.md):** MusicBrainz, the Cover Art Archive and Discogs; what is sent, matching, suggestions.
- **[Packaging, signing and updates](packaging.md)**
- **[Post-v1 fit check](post-v1-fit.md):** later features, the hooks built into v1, and warnings for later work.

**UI direction:** search-first shelves with tabs and a bottom player bar, plus a left sidebar (Playlists) and a right sidebar (now playing, then the Queue) that can be opened and closed. Light-paper theme with a warm-charcoal dark theme that follows the OS. See the decision on [Navigation and look](https://github.com/dorianclay/OpenTransorma/issues/7) and the throwaway prototype on the `prototype/navigation` branch.

## Rules that apply everywhere

1. **Tags are the ground truth.** The Library Database caches them and owns only what files can't hold.
2. **DJ Data is never altered.** Every tag write goes through the write guard.
3. **Never download cloud-only files without asking**, except to play them.
4. **Never open the Snapshot as a live database** ([ADR 0002](../adr/0002-library-database-snapshot-layout.md)).
5. **Every core API call names its Library** (hook H1): the Rust core has no global "current Library".
6. **Nothing the user decided is lost on rescan.** Derived data can be rebuilt; user decisions are stored.
