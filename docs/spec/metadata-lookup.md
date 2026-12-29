# Looking up missing Tags and covers online

Spec for v1 (#108). Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md). Suggestions are shown and accepted in the [Housekeeping Crate](housekeeping-crate.md) (#109) and written through the [tag editor](tag-editing.md)'s save. The code is `crates/opentransorma-core/src/lookup/` (tests in `lookup/tests.rs`), the worker and commands `app/src-tauri/src/lookup.rs`, the UI `app/src/lookup/` and `app/src/settings/`.

## Decisions from the issue

- **Services:** MusicBrainz first (identity, Titles, track and disc numbers, year, Album Artist), with covers from the Cover Art Archive. Discogs for Genre and Style (the Library's vocabulary follows Discogs) and for covers MusicBrainz lacks. Discogs is used only once the user pastes a Discogs personal access token in Settings.
- **Matching:** by the Artist, Album and Title the Song already has, checked against its length, one Album at a time. Acoustic fingerprinting (AcoustID) for Songs with almost no Tags is later work.
- **Off by default.** A Settings switch turns it on, and Settings says what is sent and to whom.
- **Only Artist, Album, Title and length** may leave the machine: never audio, file paths or anything else.
- **Rate limits:** MusicBrainz 1 request a second, with a User-Agent naming the app and its repository; Discogs 60 a minute. Pauses offline. Answers are cached, "not found" included, so nothing is asked twice.
- **Which Songs:** those with Tag gaps (missing Title, Artist, Album, Album Artist, Year, Genre or cover art), plus **Look up online…** for any Songs, from the Song and Album menus and Album pages.
- **Suggestions only,** stored per Song and field with the current value, the suggested value, the source, the confidence and the release it came from, plus the suggested cover. They can be dismissed and are checked again when the Song's Tags change. Accepting writes through the tag editor's save (write guard, Undo); nothing here writes a file.

## What is sent, and to whom

| To | Request | What it carries |
|---|---|---|
| MusicBrainz | release search | `release:"<Album>" AND artist:"<Artist>"` |
| MusicBrainz | recording search (a Song on no Album) | `recording:"<Title>" AND artist:"<Artist>"` |
| MusicBrainz | release lookup | a release id MusicBrainz gave us |
| Cover Art Archive | front cover | that release id |
| Discogs | release search | `artist`, `release_title` (or `track` for a Song on no Album), with the token in `Authorization: Discogs token=…` |
| Discogs | release lookup | a release number Discogs gave us, with the token |
| Discogs image host | cover image | the image address Discogs gave us, **without** the token |

- **Lengths are never sent.** They are compared on this computer, which is stricter than the issue allows.
- **Every request** carries only `User-Agent: OpenTransorma/<version> ( https://github.com/dorianclay/OpenTransorma )` besides the standard `Accept` and `Accept-Encoding`. It carries no user name or e-mail.
- **The Discogs token** goes only to the Discogs API. Redirects never forward it (ureq's default), and image downloads go without it.
- **Settings says:** "When this is on, OpenTransorma sends the artist, album and title of songs with missing tags to MusicBrainz (and to Discogs, if you add a token below) and downloads the covers it finds from the Cover Art Archive or Discogs. Lengths are compared on this computer. No audio, file names or anything else about you or your files is sent. What it finds waits in the housekeeping crate as suggestions; no file changes until you accept one."
- **Tested** against a local mock server (`lookup/tests.rs`): every request's path, query parameters and headers are checked. No test contacts the real services.

## Which Songs, and in what groups

- **Looked up:** present Songs whose Tags were read. A Song is due when it was never looked up, or when its file's size or modified time changed since it was. The scan and the tag editor record both, so any change to its Tags makes it due again.
- **Groups:**
  - A Song on an Album is looked up with every looked-up Song of that Album (`album_key`). The Album Artist, else "Various Artists" for a compilation, else the first Song's first Artist, is who is asked for.
  - A Song on no Album (a loose track) is looked up alone, by its Artist and Title. With no Title (or only the file name) it is **too little** and isn't asked about.
- **What triggers a request:** a Song of the group misses Title (none, or only the file name, as the Crate judges it), Artist, Album, Album Artist (on a non-compilation Album), Year, Genre or a front cover. This is the issue's list, whatever the Library's gap checklist says. Track number, disc number and Style are only filled alongside.
- **Covers** are judged by reading the file's front cover (`now_playing::embedded_artwork`) on the worker, never on the Library thread. A cloud-only file isn't read, because that would download it, so it is taken to have one.
- **Groups with nothing missing** are recorded as `nothing_missing` without any request. So the first pass reads each file once.
- **Look up online…** (the Song and Album [menus](browse.md#right-click-menus), Album page) queues the chosen Songs first; each is looked up with its Album even if it was looked up before. The answers usually come from the cache. While the switch is off it opens Settings instead, and nothing is queued.
- **Read-only Libraries** aren't looked up: nothing could be stored.

## Matching and confidence

- **Text** is compared after the shared fold (case, accents, spacing), with `&` read as "and" and punctuation ignored. Similarity is 1 minus the edit distance over the longer length.
- **An Album:** the release search's answers with a MusicBrainz score of at least 50, the top 3, are each fetched with their tracks. Each Song is matched to at most one track, best fits first:
  - With a Title: the Titles' similarity must be at least 0.8.
  - With no Title: the track number (and disc, when known) must be the same and the length must agree.
  - **Length:** when both are known, they must be within 3 seconds, or 2% for Songs over 2:30 (`max(3 s, 2%)`). A track whose length disagrees is never a match. A match with a checked length counts fully; one with a length unknown counts 0.95.
  - **Confidence** = 20% Album title similarity + 20% Artist similarity + 60% the Songs' average match (0 for a Song that matched no track). The best release wins.
- **A loose track:** recording search answers scoring at least 50. **Confidence** = 45% Title + 35% Artist + 20% length (half when either length is unknown). It is no match if the Title's similarity is below 0.8 or the lengths disagree.
- **Discogs** releases are matched the same way, with the top 3 search answers fetched.
- **Threshold 0.85:** below it nothing is offered (`low_confidence`). A Song's own fields (Title, Artist, track and disc numbers) use the lower of the release's confidence and the Song's match, and need 0.85 too.

## What is suggested

Only **empty** fields get suggestions. Correcting existing values is not in v1.

| Field | From | Rule |
|---|---|---|
| Title | MusicBrainz track | Songs with no Title or only the file name |
| Artist | MusicBrainz track's credit (else the release's) | |
| Album | MusicBrainz recording | loose tracks only, when the recording is on exactly one official studio Album (no compilation, live or other secondary type) |
| Album Artist | MusicBrainz release credit | on an Album that isn't a compilation |
| Year (`DATE`) | MusicBrainz release group's first release (the year only), else Discogs | |
| Track number | MusicBrainz track position | on an Album |
| Disc number | MusicBrainz medium | on a release with more than one disc |
| Genre, Style | Discogs release `genres`, `styles` (several values) | MusicBrainz genres aren't used: their vocabulary isn't the Library's |
| Cover | Cover Art Archive `front-1200` when MusicBrainz says the release has a front image, else Discogs' primary image | Album groups only; checked with `tags::write::check_cover` (JPEG, PNG, GIF, BMP or TIFF, at most 16 MB) before it is kept |

Each suggestion records its source (`musicbrainz`, `coverartarchive`, `discogs`), the release id and title, and the confidence.

## Rate limits, cache and failures

- **One request a second to each service:** MusicBrainz, the Cover Art Archive (no published limit, so MusicBrainz' polite one) and Discogs (60 a minute). Discogs images count against Discogs' limit.
- **"Slow down":** a 429 or 503 pauses that service for its `Retry-After` (else 30 s), and the group is tried again after it.
- **Offline**, a timeout or a 5xx: nothing is recorded for the group. The worker waits 30 s, then doubles the wait up to 30 minutes. **Look up…** or a settings change wakes it at once. Nothing is reported per Song. Only one line per pause is logged, without the request.
- **Discogs refuses the token** (401 or 403): Discogs is skipped until the token changes, and Settings says so.
- **Other 4xx answers** (404, a refused query) and answers too large to read count as "not found".
- **The cache** (`<app-data>/lookup/cache.db`, per device) keeps every answer, read into a small normalised form and keyed by the request's path and query (never the token). "Not found" (no answers, a 404) is asked again after **30 days**; anything found is kept. Cover images are kept in `<app-data>/lookup/covers/<sha256>`. The cache is rebuildable and not part of the Library: it can be large, and the Snapshot shouldn't carry it.

## Storage

In the Library Database (`migration_lookup.sql`):

| Table | Columns |
|---|---|
| `lookup_song` | `song_id`, `size`, `mtime` (the file when looked up), `checked_at`, `outcome` (`nothing_missing` \| `too_little` \| `not_found` \| `low_confidence` \| `matched`), `needs_discogs` |
| `lookup_suggestion` | `song_id`, `field` (`TITLE ARTIST ALBUM ALBUMARTIST DATE TRACKNUMBER DISCNUMBER GENRE STYLE COVER`), `ord`, `current` and `suggested` (JSON arrays; a cover's one value is its SHA-256), `source`, `release_id`, `release_title`, `confidence`, `media_type`, `found_at`; one row per Song and field |
| `lookup_dismissal` | `song_id`, `field`, `suggested`, `dismissed_at` |

- **Looked up again:** a Song's suggestions are replaced each time it is looked up. While its file differs from `lookup_song`'s size and modified time, its suggestions are hidden.
- **`needs_discogs`:** Genre or a cover was still missing and there was no token. Setting a token forgets those rows, so those Songs are looked up again with Discogs (MusicBrainz then answers from the cache).
- **Dismissing** stores the Song, field and value. That value is never offered again for that field of that Song, even after its Tags change. A different value is offered.
- **The cover image** lives in this device's cache. If another device opens the Library, accepting a cover there finds no image and leaves the cover out.
- **Settings** are per device, in `device.json` under `lookup`: `enabled` (default `false`) and `discogsToken`. The token is never in the Library Database or a Snapshot. It is never sent back to the UI (Settings shows "A token is saved") and never logged (`LookupSettings`' `Debug` hides it).

## The app

- **Worker** (`app/src-tauri/src/lookup.rs`): one thread. While the switch is on, it makes the next group on the Library thread, checks covers and asks the services on its own thread, and records the result on the Library thread. When nothing is due it rests for 2 minutes. After a group that needed no request it pauses 50 ms, to stay gentle on the disk and the Library thread.
- **Commands:**
  - `lookup_settings`, `lookup_set_enabled`, `lookup_set_discogs_token` (empty removes it), `lookup_status` (the worker's activity, queued Songs, a refused token, progress `{checked, due}`), `lookup_songs` (**Look up…**).
  - For the Crate (#109): `lookup_suggestions(offset, limit)` is a page by Song path then field, with the Songs it names. `lookup_accept(ids)` returns per Song `{ request: { songs, changes }, cover }`, ready for `tags_save`: `set` changes carry the value the suggestion was found against as `shown`, so a field changed on disk meanwhile is a conflict, not overwritten. A cover comes as `{ op: "pasted", data }`. `lookup_dismiss(ids)`. `lookup_suggestion_cover(id)` returns the image bytes.
- **Events:** `lookup-suggestions-changed` (stored suggestions changed), `lookup-status`.
- **The Crate** shows and accepts the suggestions in its Suggested tags group: see [Housekeeping Crate](housekeeping-crate.md), "As built (UI)".
- **HTTP client:** `ureq` 3 (MIT OR Apache-2.0), with rustls using the *ring* provider the app's updater already builds with, and `webpki-roots` (CDLA-Permissive-2.0, Mozilla's roots). Timeouts are 20 s, there are at most 5 redirects, and the system proxy is taken from the environment. Only online lookup and [Last.fm](lastfm.md) use it.

## Not in v1

- AcoustID fingerprinting for Songs with almost no Tags.
- Correcting Tags that are filled but differ from the release.
- Covers for loose tracks, and choosing among several releases.
