# OpenTransorma

An app for organizing and listening to your local desktop music library.

> **Status:** early development. The [v1 spec](docs/spec/README.md) is complete and being built ([v1 build](https://github.com/dorianclay/OpenTransorma/issues/18)); there is nothing to download yet.

## Key Features

Manage and play your digital music library in one place. It supports:

- All popular audio formats: MP3, AAC/ALAC, FLAC, Ogg Vorbis, Opus, WAV and AIFF, with gapless playback.
- Song queues.
- Extended tags, edited right in the app: multi-value fields with custom separators per field, overridable per song (defaults to `\\`). DJ data like Serato cues is never touched.
- View by song features like artist, playlist, album, genre and style.
  - From any item in the library, go to its artists, album, genre, etc.
  - Multi-artist songs show up under all artist profiles.
- Or view by your local file tree. Moving files to keep things tidy on the disk is coming after v1.
- Playlists and folders of playlists.
- Fuzzy search.
- A Housekeeping Crate that gathers everything needing attention in one place: new songs, missing tags, inconsistent spellings.
- Extended artwork (not just the album cover: scan your leaflets too!). Coming after v1.
- Quality-of-life: normalization, EQ, limiter.
- Managing multiple libraries: uses a lightweight and open, portable database to keep track of information that's not stored in each file's metadata, so you can take your library with you! It works with libraries in OneDrive or iCloud Drive, without downloading your whole collection just to scan it.
- Linux, macOS, and Windows.

Its design is modern, but relaxed, because you should be focusing on your music!

## Contributing

- [v1 spec](docs/spec/README.md), [decisions](docs/adr/) and [glossary](GLOSSARY.md)
- [Development setup](docs/development.md)

## License

[MIT](LICENSE)
