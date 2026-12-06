# Glossary

**Library**
A collection of Songs the user organizes and listens to, made of one Root Folder (the folder where the user's music already lives) plus its Library Database. Users never have to move their files to create a Library. A user may have several Libraries.

**Root Folder**
The existing folder on disk that a Library is built from. All Song locations are recorded relative to it, so the Library still works when the folder is moved or opened on another machine.

**Library Database**
Everything about a Library that does not live in the Songs' own Tags: Playlists, Separator settings, Recording links, Listening History, artwork links, and a cache of Tag values. Its portable form is the **Snapshot**, kept inside the Root Folder so the Library travels with the folder.

**Snapshot**
The saved copy of a Library Database inside the Root Folder. Only one device at a time may have a Library open for changes. If two devices changed it separately, the user decides which changes to keep; Plays from both are always kept.

**Song**
One playable audio file in a Library. Its identity survives moves and renames, including ones made outside the app. A Song whose file can no longer be found is **Missing**: it keeps its place in Playlists and its Listening History until the user relinks or removes it.

**Cloud-only**
A Song whose file exists in the Root Folder but whose contents are stored only in the cloud (OneDrive, iCloud Drive…) until something downloads it. The app never downloads a file just to scan it.

**Recording**
The music itself, independent of any one file. Several Songs can be copies of the same Recording (a single, the album cut, a compilation copy), so a Recording can appear on several Albums. Remixes and edits are different Recordings (see Version).

**Version**
A different Recording of the same piece of music: a remix, edit, extended mix, live or acoustic take, instrumental. The user can mark a Song as a version of another Recording; the two stay separate Recordings with their own Plays, and each lists the other as another version.

**Album**
A release that Songs belong to, identified by Album Artist and Album title (compared case-insensitively). Songs marked as compilations belong to an Album by "Various Artists". Songs with no Album tag are not an Album: they are their Artist's **Singles & Loose Tracks**.

**Housekeeping Crate**
The place where the user reviews and fixes everything in their Library that needs attention: new Songs to review, missing Tags, suspicious Separators, Recording-link and version-link suggestions, Missing Songs, failed tag writes, and files that could not be imported. Named after the crates in a record store. A Song is **New** there from the moment it is first found (after the Library's first scan) until the user marks it reviewed or edits it. Any item can be **Dismissed**; it returns only if the data behind it changes.

**Tags**
The metadata stored inside a Song's file (title, artist, album, genre…). Tags are the ground truth: the Library Database caches them and never overrides them, and edits made in the app are written back to the file.

**Separator**
The character sequence that splits a single tag value into several values (e.g. `Charli xcx, Billie Eilish` → two Artists). Each Library sets a default per tag field (Artist might use `, ` and Genre ` / `; the default is `\\`), and an individual Song may override it. Tags that already hold several values natively are never split. Names on the Library's **Split Exceptions** list (e.g. "Tyler, The Creator") are never split.

**Facet**
A tag-derived dimension the Library can be browsed by: Artist, Album, Genre, Style. Genre is broad (Electronic) and Style is specific (House), following Discogs and Mp3tag conventions. Facets are independent of each other: a Style is not nested under a Genre. A Song with several values in a Facet appears under each of them.

**Listening History**
The record of every **Play**, owned by the Library Database. Play counts and last-played times are derived from it.

**Play**
One listening of a Song: when it started, how long it played, on which device, and the Song's artist, title and album as they were at that moment. A listening counts as a Play once the user has actually heard at least half the Song or 4 minutes, whichever comes first; Songs of 30 seconds or less never count.

**Queue**
The ordered list of Songs the player works through on one device. A Queue is **started from** something (an Album, Playlist, Artist, Genre, Style, folder or search), and each entry remembers whether it came from that source or was added by the user.

**DJ Data**
Tags written by DJ software (e.g. Serato cue markers, beatgrids). They are never altered or lost when the app writes Tags.

_Avoid_: "Sub-genre": use Style.
_Avoid_: "Crate" on its own: in this app it only ever means the Housekeeping Crate, never a Playlist (in DJ software such as Serato, a crate *is* a playlist).
_Avoid_: "metadata" when you specifically mean Tags (file-owned) vs. Library Database data (app-owned).
