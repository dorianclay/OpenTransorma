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

## Install

There are no releases yet. When there are, they'll be on the [Releases](https://github.com/dorianclay/OpenTransorma/releases) page, each with a `SHA256SUMS.txt` to check your download against. The app isn't notarized by Apple or code-signed for Windows yet, so your system will warn you the first time you open it.

- **macOS 12 or later** (Apple Silicon and Intel): open the `.dmg` and drag OpenTransorma to Applications. The first time, open the app once, then go to **System Settings → Privacy & Security** and click **Open Anyway**. Or, in Terminal:

  ```sh
  xattr -dr com.apple.quarantine /Applications/OpenTransorma.app
  ```

  After an update, macOS may ask again for access to your music folders.
- **Windows 10 (1809) or later**: run the `-setup.exe` installer (or the `.msi`). If Windows says "Windows protected your PC", click **More info → Run anyway**.
- **Linux** (x86_64; Ubuntu 22.04, Fedora 38 or newer): either the `.AppImage` (`chmod +x OpenTransorma_*.AppImage`, then run it), or the `.deb` / `.rpm` (`sudo apt install ./OpenTransorma_*.deb`, or `sudo dnf install ./OpenTransorma-*.rpm`).

The app checks for new releases and offers them with **Update available · Restart to update**; it never updates by itself or while a Song is playing. The `.deb` and `.rpm` don't update themselves: install the newer package from a later release instead.

## Contributing

- [v1 spec](docs/spec/README.md), [decisions](docs/adr/) and [glossary](GLOSSARY.md)
- [Development setup](docs/development.md) and [releasing](docs/releasing.md)

## License

[MIT](LICENSE)
