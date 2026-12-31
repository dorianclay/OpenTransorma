# OpenTransorma

OpenTransorma is a music player for the music you already have, in a folder on your computer. Point it at that folder and it builds a library around it: browse by artist, album, genre and style, search, make playlists, fix tags, and play everything gaplessly. It's local-first: no account, no streaming, no server. Playlists, play history and your other decisions live in a small file inside the music folder, so the library travels with it. If the folder is synced by OneDrive or iCloud Drive, you can open it on another computer, and on macOS the app never downloads your whole collection just to scan it. It runs on macOS, Windows and Linux.

<img width="1840" height="1196" alt="Screenshot 2026-12-06 at 13 52 42" src="https://github.com/user-attachments/assets/315e60fd-a578-4eb0-8ff3-a562203da9e2" />

## Beta

The first public release, **OpenTransorma (beta) 0.2.0**, does everything listed under [What it does](#what-it-does), but it's new, so keep a backup of your music folder. Known gaps:

- **Unsigned builds.** The app isn't notarized by Apple or code-signed for Windows yet, so your system warns you the first time you open it (see [Install](#install)). On macOS, it may ask again for access to your music folders after each update.
- **Windows** hasn't been checked on a real machine yet. The app is built to recognize OneDrive's cloud-only files and skip them in a scan, but without the extra block on downloads that macOS has, so a scan might download some. Also unchecked: that the library is saved before Windows goes to sleep. **Download & read** for cloud-only files also still needs a hand check on real iCloud Drive and OneDrive folders.
- **Converting to AAC on Windows** is built but hasn't been tried on a real Windows machine.
- **Updating from one release to the next** hasn't been tested on every system yet.
- If two computers both changed the library while apart, you choose which side's changes to keep (**Keep mine** or **Keep theirs**); plays from both are always kept. Merging the two comes later.

## What it does

### Your library and scanning

- Uses the folder where your music already lives. Nothing is moved or copied to make a library.
- Plays MP3, AAC and ALAC (m4a), FLAC, Ogg Vorbis, Opus, WAV and AIFF. Imports `.m3u` and `.m3u8` playlists it finds in the folder.
- A first scan lists every file almost at once, then reads tags in the background; you can browse while it works. Changes made by other apps (a tag editor, Serato, a file you moved or renamed) are picked up while the app is open, and moved or renamed files keep their playlists and plays.
- **Cloud-only files** (OneDrive, iCloud Drive) are never downloaded just to scan them on macOS; on Windows this is [not checked yet](#beta). Tags another computer already read are reused; the rest wait in the housekeeping crate until you choose **Download & read** (it shows how much will be downloaded first). Playing a song downloads it, as you'd expect.
- Files that can't be played (damaged, empty, copy-protected, unsupported) are listed in the housekeeping crate with the reason in plain words, not silently dropped. MP3s with slightly damaged tags that still play are imported anyway.
- A song whose file disappears is marked missing, keeping its place in playlists and its play history until you relink or remove it.

### Browsing and search

- Tabs for Home (recently added, recently played, top genres), artists, albums, genres, styles, playlists and files, with a page for every artist, album, genre, style and song.
- Songs with several artists or genres show up under each of them, using the separators you set (for example `, ` for artists), with exceptions such as "Tyler, The Creator".
- Albums, singles and loose tracks: songs with no album appear on their artist's page.
- The files tab shows your music folder as a tree.
- Search as you type across titles, artists, albums, genres and styles. Accents and case don't matter (`journee` finds "Journée"), and a typo gets a "Did you mean …?".
- Light and dark themes, following your system by default.

### Playback and the queue

- Gapless playback, including m4a files.
- Loudness normalization, on by default: from ReplayGain tags when the file has them, otherwise measured in the background (and never written to your files), with album gain when you play an album in order. A limiter prevents clipping.
- One queue you can reorder, with play next, add to queue, shuffle (which avoids the same artist twice in a row) and repeat (all or one). Replacing the queue can be undone.
- The queue, its position, and shuffle and repeat are kept on each computer, and the app reopens paused where you left off.
- Plays are counted the way Last.fm counts them (half the song or 4 minutes), for your play history.
- **Last.fm** (off until you connect it in Settings): sends your plays to your Last.fm profile, with your own Last.fm API key; creating a new key needs a paid Last.fm Pro account. Plays made offline wait and are sent later, and a switch pauses sending. It can also show what's playing now on your profile (off by default). Only the artist, title, album, album artist, length and start time are sent.
- An optional **waveform** of the playing song in the play bar, colored by frequency (off until you turn it on in Settings, under Appearance), with a choice of colors, shape, and height.

### Playlists

- Playlists and folders of playlists, nested as deep as you like, in a sidebar and as cards with artwork.
- Add by dragging, from any song's menu, or save the queue as a playlist. Sort a playlist's view, then apply that order or go back to the previous one.
- Play or shuffle a whole folder of playlists.
- Export a playlist, or a folder of them, as `.m3u8` files.

### Tag editing

- Edit one song, many at once, or a whole album: the common fields plus any custom text field, and the cover (pick a file or paste an image).
- Multi-value fields (several artists, genres or styles) are edited as chips, with suggestions from your library as you type.
- **DJ data is never touched.** Serato cues, beatgrids and similar data are checked before and after every save, and a save that would change them is undone and reported. Lyrics and other fields you don't edit are kept.
- Undo for the last edit, and a clear question when another app changed the same field meanwhile.

### The housekeeping crate

One place, the **Housekeeping** tab, to review what needs attention, without pop-ups:

- Problems: failed tag saves (retry them) and files that can't be played.
- Decisions: missing songs (relink, swap in another copy, or remove), files that match more than one song, playlist files that changed on disk, playlist entries that matched no song, and songs you added yourself with a note.
- New songs to review, and tag gaps on a checklist you choose (missing artist, year, cover…), spelling variants ("AC/DC" and "AC / DC": pick one), and separators that look wrong.
- **Online lookup** (off until you turn it on in Settings): fills empty tags and covers from MusicBrainz and the Cover Art Archive, and genres and styles from Discogs if you add a Discogs token. Only the artist, album and title of the songs it looks up are sent; nothing changes until you accept a suggestion.
- **Same recording**: suggests songs that are copies of the same music (a single and the album version), so a missing copy can be replaced by another.
- **Versions**: suggests remixes, edits and live takes of a song, and links them so each lists the others.
- Anything can be dismissed, and accepting or rejecting a link can be undone.

### Import

- Drop files or folders on the window (or use Import…) to prepare them before they join the library: edit their tags, look them up online, and see gaps, problems and duplicates of songs you already have (skip, replace or keep both).
- Your original files are never changed. Import copies them into your music folder, organized the way your library already is (it learns the folder and file-name pattern, or you can write your own), and then offers to move the originals to the Trash.
- Store WAV and AIFF files as FLAC (suggested), or convert lossless files: to FLAC everywhere, to AAC on macOS and Windows, and to ALAC on macOS.

### Using it on several computers

- The library's own data (playlists, plays, links, separators) is kept in a small `.opentransorma` folder inside your music folder, saved about every 10 minutes while there are changes, when you quit, and before the computer sleeps.
- Only one computer at a time edits a library. If another has it open, you can open it read-only, wait, or take over.
- If both changed it while apart, you choose which changes to keep; plays from both are always kept.

### Appearance and the app icon

- Choose light, dark or the system's appearance.
- Choose the app icon: the record crate in one of several colors or your own, with or without a tile behind it.

### Updates

- The app checks for new releases and shows **Update available · Restart to update**. It never updates by itself or while a song is playing.

## Coming later

Planned or decided:

- **Merging** a library that two computers changed while apart, instead of choosing one side ([#57](https://github.com/dorianclay/OpenTransorma/issues/57)).
- **Windows code signing** through SignPath Foundation, once the project has a public release and some history ([#47](https://github.com/dorianclay/OpenTransorma/issues/47)).
- **Checks on real Windows with OneDrive** ([#46](https://github.com/dorianclay/OpenTransorma/issues/46)).

Ideas the design leaves room for, in no particular order and with no promises: moving and renaming files from the app, extended artwork (back covers, scanned booklets), EQ settings, several libraries at once, ratings, smart playlists, crossfade, AAC conversion on Linux, and builds for Windows and Linux on ARM.

## Install

Download the latest version from the [Releases](https://github.com/dorianclay/OpenTransorma/releases) page. Each release has a `SHA256SUMS.txt` to check your download against. The app isn't notarized by Apple or code-signed for Windows yet, so your system will warn you the first time you open it.

- **macOS 12 or later** (Apple Silicon and Intel): open the `.dmg` and drag OpenTransorma to Applications. The first time, open the app once, then go to **System Settings → Privacy & Security** and click **Open Anyway**. Or, in Terminal:

  ```sh
  xattr -dr com.apple.quarantine /Applications/OpenTransorma.app
  ```

  After an update, macOS may ask again for access to your music folders.
- **Windows 10 (1809) or later**: run the `-setup.exe` installer (or the `.msi`). If Windows says "Windows protected your PC", click **More info → Run anyway**.
- **Linux** (x86_64; Ubuntu 22.04, Fedora 38 or newer): either the `.AppImage` (`chmod +x OpenTransorma_*.AppImage`, then run it), or the `.deb` / `.rpm` (`sudo apt install ./OpenTransorma_*.deb`, or `sudo dnf install ./OpenTransorma-*.rpm`).

The `.deb` and `.rpm` don't update themselves: install the newer package from a later release instead.

## Reporting problems

Please [open an issue](https://github.com/dorianclay/OpenTransorma/issues/new) with your system (macOS, Windows or Linux, and its version), the app version, what you did and what happened. If the housekeeping crate or a notice shows an error, its **Details** are useful to include. Please don't attach your music files.

The app keeps a log file, and attaching it helps a lot. Open **Settings → Diagnostics** and click **Show log file**: it opens the folder with `opentransorma.log` (and up to four older logs) in Finder, Explorer or your file manager. The log records what the app did (how many files a scan found, when the library was saved) and what went wrong, with timestamps. It doesn't hold your music files or a list of your library, and it doesn't name your songs or their tags; an error can mention the folder your library is in. Where it is:

- **macOS:** `~/Library/Logs/io.github.dorianclay.opentransorma`
- **Windows:** `%LOCALAPPDATA%\io.github.dorianclay.opentransorma\logs`
- **Linux:** `~/.local/share/io.github.dorianclay.opentransorma/logs`

## Building from source and contributing

- [Development setup](docs/development.md): the toolchain, the layout and the common commands.
- [The v1 spec](docs/spec/README.md), [decisions](docs/adr/) and [glossary](GLOSSARY.md).
- [Releasing](docs/releasing.md).

## Licence and credits

OpenTransorma is released under the [MIT licence](LICENSE).

- Online lookup uses data from [MusicBrainz](https://musicbrainz.org/), covers from the [Cover Art Archive](https://coverartarchive.org/), and genres, styles and covers from [Discogs](https://www.discogs.com/) when you add a Discogs token. OpenTransorma isn't affiliated with any of them.
- Plays are sent to [Last.fm](https://www.last.fm/) when you connect it. OpenTransorma isn't affiliated with Last.fm.
- Icons from [Heroicons](https://heroicons.com/) (MIT).
