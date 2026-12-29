# Queue and playback

Spec for v1. Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md); the engine choice (Symphonia + cpal behind a `Player` trait) is in [ADR 0001](../adr/0001-rust-core-tauri-react.md).

## The Queue

- **One flat Queue**, reorderable, on the right sidebar's **Queue** tab.
- **Play** on any Song in a list **replaces** the Queue with that whole list, in the order shown, starting at that Song. A toast offers **"Queue replaced · Undo"**.
- **Play next** inserts the Song right after the current one. **Add to queue** appends it to the end. Both also work for a whole Album, Artist, Genre or Style, from its [menu](browse.md#right-click-menus).
- **Starting order**, which always matches what the user was looking at:
  - **Album:** disc and track order.
  - **Artist:** their Albums oldest to newest, each in track order, then Singles & Loose Tracks.
  - **Genre / Style / Playlist:** the order shown on the page.
  - **Folder:** file order.
  - **Search results:** ranked order.
  - **Songs picked by hand** (Play on a selection, or on a Song away from any list): just those, in the order shown.
- **Played Songs** stay above the current one, greyed out and clickable. Only the **last 50** are kept in the Queue; the full record is Listening History.
- **End of Queue:** playback stops. Repeat-all wraps back to the start.

### In the right sidebar

- **Two tabs** (#130): **Details** (the Song playing now) and the Queue, its tab labelled with the count: "Queue: 12 songs", "Queue: 1 song", or just "Queue" when it's empty (the panel then says "The queue is empty."). There is no separate count line. Only the chosen tab's panel is drawn; the Queue scrolls to the current Song each time its tab is opened. Left/Right, Home and End move between the tabs.
- **Opening it:** the top bar's right-hand button (after Settings, a window with a right-hand sidebar, mirroring the Playlists toggle) shows or hides the sidebar on whichever tab it was on. The player bar's **Queue** button (Heroicons' queue list) opens it straight on the Queue tab, or closes it when it's already open on the Queue. Whether it's open (`opentransorma.sidebar.right`) and which tab is chosen (`opentransorma.sidebar.right.tab`, Details by default) are kept per device.
- **Details:** the artwork embedded in the file (the front cover, else the first picture; never read from a Cloud-only file, since that would download it), the title, jump-links to its Artists, Album, Genres and Styles and to its folder, and its Tags under **Tag details**.
- **Clicking** any entry, played or not, plays it. Each entry can be **removed**.
- **Right-clicking** an entry opens the [Song menu](browse.md#right-click-menus) with **Remove from queue**. Its **Play** jumps to that entry instead of replacing the Queue (off for the one playing), and both act on the entry, since a Song can be in the Queue more than once. An entry whose Song is no longer in the Library can only be removed.
- **Reordering:** drag an entry by its handle, or focus the handle and press Up/Down. Escape cancels a drag. The current Song stays current wherever it is moved.
- **"Queue replaced · Undo"** shows for 8 seconds after Play, and only when there was a Queue to replace (Play into an empty Queue offers nothing). Undo works until the Queue is next edited (Play next, Add to queue, moving or removing), whether or not the toast is still up.

### Built for a second tier later

Every Queue entry records its **origin**: `user` (Play next / Add to queue) or `source` (came from the list the Queue was started from, along with which Album, Playlist, Facet, folder or search, or that the Songs were picked by hand). v1 shows everything as one list. A future two-tier Queue (a hand-built "Next up", then "Next from: …" and recommended Songs) can be built on these origins without changing the model. Recommendations are out of scope for v1.

## The player bar

- **Lower left:** the playing Song's artwork, 60 px square (the artwork embedded in its file, else its Album's cover, else the warm placeholder), with its title and Artist beside it. Clicking the artwork or the title **opens** the Song (#127, [Browse](browse.md#opening-a-song)); the artwork is left out of the keyboard order since the title does the same.
- **Centre:** shuffle, previous, play/pause, next and repeat over the **seek bar**. The centre column takes half the bar's width (the sides a quarter each, so it stays centred) and the seek bar fills it up to 720 px, with the elapsed and total time either side (#158). The user can have the Song's [waveform](waveform.md) in its place.
- **Right:** the volume (its speaker crossed out at no volume) and the Queue button.
- **Sliders** (seek and volume) have no knob: a plain track filled up to the value, which thickens on hover and keyboard focus and shows the focus ring. Pointer and keyboard work as on any slider, and screen readers hear the value in words ("1:05 of 3:20", "80%").

## Shuffle and repeat

- **Shuffle** reorders the **rest of the Queue in place**, where the user can see it. Turning it off restores the original order. Shuffle also avoids putting two Songs by the same Artist back to back where it can.
- Album, Playlist, Artist, Genre and Style pages each have a **Shuffle play** button.
- **Repeat:** off / repeat the whole Queue / repeat one Song.

## Playback

- **Gapless** between consecutive Songs, always. That includes m4a, by reading `iTunSMPB` and edit lists; this is known engine work.
- **No crossfade in v1**. It may come later as an opt-in setting.
- **Normalization, on by default,** to -18 LUFS (the ReplayGain 2.0 reference level, so tagged and measured Songs match):
  1. Use the file's **ReplayGain** tags when present. Ignore `iTunNORM`.
  2. Otherwise, measure loudness with **EBU R128** in the background and store it in the Library Database (`song.loudness_lufs`, `song.true_peak`). Never write it to the file, because the file may carry DJ Data. Writing ReplayGain tags may become an explicit user action later.
  3. Use **album gain** when the Queue was started from an Album and is playing in album order, and **track gain** otherwise. Concretely, a Song plays at album gain when its entry came from an Album (origin `source`, Album) and shuffle is off. Songs added with Play next or Add to queue use track gain. Reordering by hand keeps album gain, since the Album's Songs still play at their loudness relative to one another.
  4. A **look-ahead limiter** after the gain stage prevents clipping. EQ also sits in this chain, with per-device settings.
- **Cloud-only Songs:** when a Song starts, prefetch the next one (two on slow connections) so the change of Song stays gapless. If the next Song isn't downloaded in time, wait at the boundary and show "Downloading…". If it can't be fetched, for example offline, skip it and say so. Missing Songs in the Queue are skipped and flagged.

## The OS media controls

The OS sees OpenTransorma as the music app that is playing (#161): media keys, headphone and Bluetooth buttons and the system's media controls drive it, and show the Song playing.

- **Where:** macOS's Now Playing (Control Center and the menu bar) and its remote commands, through MediaPlayer (`MPNowPlayingInfoCenter`, `MPRemoteCommandCenter`); Windows' System Media Transport Controls (media keys, the volume flyout, the lock screen); MPRIS over D-Bus on Linux. Windows and Linux go through the `souvlaki` crate (MPRIS through zbus, so no libdbus). All of it lives in the app (`app/src-tauri/src/media_controls.rs`), never in the core crate.
- **Commands:** play, pause, play/pause, next, previous and seeking to a point take the same paths as the player bar's buttons, so the UI follows as usual. Stop pauses (the app has no stopping). Windows' fast-forward and rewind, and MPRIS's Seek, move 10 s (or as far as asked). MPRIS's Raise brings the window to the front and Quit quits the app as usual (saving and publishing first). macOS's skip-forward/backward commands aren't taken, since they would replace next and previous in its controls.
- **What's shown:** the title (else the file name), Artist, Album, duration, the embedded artwork (as in Details: never read from a Cloud-only file), playing or paused, and the position. It is sent again when the Song changes, on play and pause, on a seek (from the app or the OS), and when the Song's tags or artwork are edited. The position isn't sent while playing on as expected: the OS moves it on by itself. It is checked once a second, and sent when it is more than 1.5 s from where the OS thinks it is.
- **When:** nothing is shown until something has played since the app started, so a Queue reopened paused doesn't take the media keys from another app. Waiting for a download shows as paused. When playback stops (the end of the Queue, or the Library closing) the controls are cleared.
- **Artwork:** macOS is given the image itself; Windows and Linux a file, the current cover only, in the app's cache folder (`now-playing/`). On Windows a Song without artwork shows the app's icon, since Windows would otherwise keep the last one.
- **macOS:** the app is the "now playing" app while it has Now Playing info, its playback state is playing or paused, it handles the remote commands, and its audio plays through its own output. All MediaPlayer calls are made on the main thread. Run unbundled (`tauri dev`), Now Playing shows the executable's name and icon rather than the app's.

## What counts as a Play

A Play is recorded when the Song is **longer than 30 s** and the user has **actually listened** to **at least half of it or 4 minutes**, whichever comes first. This is Last.fm's rule, so a Play can be sent to [Last.fm](lastfm.md) as it is.

- **Seeking:** jumping forward does not count as listening time.
- **Pausing:** pausing and resuming is still one Play.
- **Repeat-one:** each full pass is a new Play.

Plays are written to the device's event log and the Library Database as specified in [Library Database](library-database.md).

## Saved per device

The Queue (with origins), the current position, and shuffle and repeat state are saved in **app-data, per device**. They never go in the Library Database. The app reopens **paused** where it left off.

The **volume** is remembered per device too, with normalization and the EQ in `device.json`, and applied when the app starts. A Queue reopened paused can't be seeked until it resumes, because the player loads the Song only then.
