# Research: Portable Library Database under cloud sync

Ticket: [#4 Portable database file under cloud sync](https://github.com/dorianclay/OpenTransorma/issues/4)
Date: 2026-12-04

## Question

Each Library keeps a portable **Library Database** inside the user's music folder (the **Root Folder**), using root-relative paths. The owner's Root Folder is a OneDrive folder on macOS with Files On-Demand. We already decided that only one machine has a Library open at a time: the app takes a lock, writes atomically, and warns if another device holds the lock. Expected scale is about 100k songs, plus cached tags, playlists and one event per play.

This doc answers four things:

1. How each candidate store behaves inside folders synced by OneDrive, iCloud Drive, Dropbox, Google Drive and Syncthing.
2. What happens with placeholder (online-only) files.
3. Which atomic-write patterns are safe on each OS.
4. How to build a cross-device "one machine at a time" lock.

## Recommendation (TL;DR)

1. **Format: SQLite, hybrid layout.** The live **working copy** stays in per-user app-data, outside any synced folder. The Root Folder holds only a **snapshot**: one self-contained SQLite file in rollback (`DELETE`) journal mode. The snapshot is written to a temp file next to the target and then swapped in with an atomic rename. The app never opens a database connection directly on a file inside the Root Folder.
2. **Journal mode:** `WAL` with `synchronous=NORMAL` or `FULL` for the local working copy. The snapshot is always `journal_mode=DELETE`, so it is one file with no `-wal` or `-shm` sidecars when at rest.
3. **Snapshot cadence:** On Library close, on app quit or suspend, and every ~10 minutes while there are unsaved changes. Not on every write, because every snapshot re-uploads the whole file.
4. **Lock:** An advisory **lease file** (`.opentransorma/lock.json`) in the Root Folder holding device ID, session ID, a heartbeat counter and the snapshot generation. Write it with the same temp-and-rename pattern. Treat it as a best-effort warning, not mutual exclusion. Back it up with **generation lineage** in the snapshot so that divergence is *detected* when the lock fails, for example when two devices are offline at once.
5. **Recommended hardening:** Store listening events as well as the snapshot as **per-device append-only files** (`events/<device-id>/…`). Each file has a single writer, so a sync client never sees a conflict there. If two devices ever diverge, the highest-value data merges with no loss.

Details, sources and risks follow.

---

## 1. Why the database must not be live inside a synced folder

### SQLite's own position

- SQLite does not test or support network or shared-filesystem use. "the SQLite library is not tested in across-a-network scenarios, nor is that reasonably possible", and "Rely upon it at your (and your customers') peril." It says SQLite is "designed for situations where the data and application coexist on the same machine." ([sqlite.org/useovernet.html](https://www.sqlite.org/useovernet.html))
- A copy made in the middle of a transaction is corrupt. "Systems that run automatic backups in the background might try to make a backup copy of an SQLite database file while it is in the middle of a transaction. The backup copy then might contain some old and some new content, and thus be corrupt." ([howtocorrupt §1.2](https://www.sqlite.org/howtocorrupt.html)) A sync client uploading a live database is exactly such a background copier.
- Separating the database from its journal corrupts it. The page lists "Copying a database file without also copying its journal" and moving or deleting hot journals as corruption causes (§1.3, §1.4). Sync clients upload files independently and in no particular order, so the `.db` and its `-journal` or `-wal` can arrive at another device out of step.
- SQLite locks are local to one machine. SQLite "depends on the underlying filesystem to do locking as the documentation says it will" (§2.1). OneDrive, Dropbox and the other sync clients do not carry POSIX or Windows byte-range locks between devices, so SQLite's own locking does nothing across machines.

### Rollback journal vs WAL in a synced folder

| | Rollback (`DELETE`) | WAL |
|---|---|---|
| Files at rest | One `.db`. The `-journal` exists only during a transaction. | `.db` + `-wal` (persistent state) + `-shm` |
| Cross-host access | Works on network filesystems in limited cases | "WAL does not work over a network filesystem", because the `-shm` index is shared memory ([wal.html §1, §2.2](https://www.sqlite.org/wal.html)) |
| Danger if synced live | A torn upload of `.db` during a write, or `.db` arriving without its hot `-journal` | Committed data can sit only in `-wal`: "If a database file is separated from its WAL file, then transactions that were previously committed to the database might be lost, or the database file might become corrupted." ([wal.html §4](https://www.sqlite.org/wal.html)) |
| Persistence of mode | n/a | WAL mode "is persistent; after being set it stays in effect across multiple database connections" ([pragma.html](https://www.sqlite.org/pragma.html)) |

So, if a live database had to sit in the synced folder, rollback mode would be less bad, because at rest it is one file. But neither mode is safe while a sync client copies the file mid-write. Apple says the same about Core Data's SQLite store in WAL mode: simply copying the store file "will likely cause data loss and inconsistency" ([Apple QA1809](https://developer.apple.com/library/prerelease/ios/qa/qa1809/_index.html)). Apple's retired iCloud Core Data design also kept the SQLite file on the device and synced only transaction logs ([Apple, Using the SQLite Store with iCloud](https://developer.apple.com/LIBRARY/ios/documentation/DataManagement/Conceptual/UsingCoreDataWithiCloudPG/UsingSQLiteStoragewithiCloud/UsingSQLiteStoragewithiCloud.html)).

User reports agree with the docs. Zotero (SQLite) has long-running forum threads on corruption when its live database sits in Dropbox or other synced folders, and vendors such as Thomson Reuters tell users not to put live databases in OneDrive ([Zotero forum](https://forums.zotero.org/discussion/comment/244652), [Thomson Reuters](https://www.thomsonreuters.com/en-au/help/software-assistant/platform/cannot-use-onedrive-and-other-cloud-software-with-.html), [Xojo forum](https://forum.xojo.com/t/sqlite-files-on-icloud-or-dropbox/87972)). These are anecdotes and the risk is disputed in places. They are consistent with the mechanism above.

### Other candidates

| Store | Verdict in a synced folder | Source |
|---|---|---|
| **LMDB** | Ruled out for the synced file. "Do not use LMDB databases on remote filesystems, even between processes on the same host. This breaks flock() on some OSes, possibly memory map sync, and certainly sync between programs on different hosts." It also uses a separate lock file, and its memory-mapped data file only grows, so every resize means a large re-upload. Usable as a local working store, but it has no advantage over SQLite here and is weak for ad-hoc queries. | [lmdb.h Caveats](https://raw.githubusercontent.com/LMDB/lmdb/mdb.master/libraries/liblmdb/lmdb.h) |
| **DuckDB** | Same single-file-plus-`.wal` shape as SQLite. One read-write process, coordinated by file locks. The docs say "Exercise extra caution when accessing a DuckDB database file in a shared directory." It is an analytics (OLAP) engine, a poor fit for many small OLTP writes such as play events and tag edits. It could be an optional analytics sidecar reading the SQLite snapshot. | [duckdb.org concurrency](https://duckdb.org/docs/2.0/connect/concurrency.html) |
| **Plain JSON (one file)** | Safe with temp-and-rename. Rewriting a ~100k-song library on every save is slow, and loading and querying it needs a full in-memory parse. No indexes, no transactions. | n/a (engineering judgement) |
| **Append-only files** (JSONL per device) | Behaves best under sync, *if each file has exactly one writer*. A sync client sees growing files that nobody else touches, so conflicts are impossible. Needs compaction and a query layer on top, so it is good for events and poor as the main store. | Syncthing and Dropbox conflict rules below |
| **Hybrid: local SQLite + atomic snapshot** | The sync client only ever sees complete, closed, self-consistent files that appear via rename. Keeps SQL, indexes and transactions locally. | Built from [VACUUM INTO](https://www.sqlite.org/lang_vacuum.html), [backup API](https://www.sqlite.org/backup.html), and the rename semantics in §3 |

## 2. Sync-client behaviour

### Conflicts (the core risk once two devices write)

| Client | Conflict behaviour | Source |
|---|---|---|
| **Dropbox** | Writes a `… (<user>'s conflicted copy <date>)` file when "Two users change the same file at the same time", when "Someone edits a file offline while someone else edits the same file", or when "A file is left open on another user's computer, which Dropbox saves as a new edit." | [Dropbox help](https://help.dropbox.com/organize/conflicted-copy) |
| **OneDrive** | Keeps both versions and adds the computer name to one of them (`Library-MACBOOK.db`) when it cannot merge. Office files are an exception, since co-authoring can merge them. The pattern is documented by university IT and in Microsoft Q&A threads. Microsoft's own [duplicate-files article](https://support.microsoft.com/onedrive/duplicate-files-in-onedrive) mostly covers credential problems. | [UWindsor KB](https://uwindsor.teamdynamix.com/TDClient/1975/Portal/KB/Article/29832/Known-Issue-OneDrive-duplicate-files), [MS Q&A](https://learn.microsoft.com/en-us/answers/questions/456703/sharepoint-duplicate-files-in-onedrive-with-file-n) |
| **Syncthing** | Renames the older-mtime copy to `<name>.sync-conflict-<date>-<time>-<device>.<ext>` and propagates that copy as a normal file. Detects changes with a watcher (batched 10 s) plus hourly full rescans of mtime, size and permission bits. Writes incoming files to a temp file and then moves it into place. | [docs.syncthing.net/users/syncing.html](https://docs.syncthing.net/users/syncing.html) |
| **iCloud Drive / Google Drive** | Both keep a duplicate when a conflict occurs. Neither has a primary-source page found that documents the naming scheme for non-Apple and non-Google file types. Expect a suffix (`name 2.db` on iCloud, versions or duplicates on Drive). | Not verified; treat as a gap |

**Takeaway:** No client merges binary files. Two writers produce a second file, never a merged one. That is acceptable *if the app looks for it*. The design below checks for conflicted siblings of the snapshot and of the lock file, matching on the base name and on each client's suffix pattern.

### Files-on-demand and placeholders

- **OneDrive on macOS** uses Apple's File Provider. It cannot be turned off from macOS 12.1 onward, and the sync root lives under `~/Library/CloudStorage/OneDrive-*`. Opening an online-only file downloads it. "Always keep on this device" pins a folder and also covers new files added to it, *but* macOS can still evict data from pinned files under disk pressure, except files that have a clone. ([MS support: Files On-Demand for Mac](https://support.microsoft.com/office/save-disk-space-with-onedrive-files-on-demand-for-mac-529f6d53-e572-4922-a585-e7a318c135f0), [Tech Community blog](https://techcommunity.microsoft.com/blog/onedriveblog/inside-the-new-files-on-demand-experience-on-macos/3058922))
- **OneDrive on Windows** uses Cloud Files placeholders. `FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS` (0x00400000) marks content that is not local, and the Pinned attribute means "Always available" (`attrib +p`; `CfSetPinState` from the API). ([MS Learn: Files On-Demand states](https://learn.microsoft.com/en-us/OneDrive/files-on-demand-windows), [CfSetPinState](https://learn.microsoft.com/en-us/windows/win32/api/cfapi/nf-cfapi-cfsetpinstate), [placeholder guidance](https://learn.microsoft.com/en-us/windows-hardware/drivers/ifs/placeholders_guidance))
- **iCloud Drive** with "Optimize Mac Storage" turns evicted files *dataless*. Since Sonoma there are no `.icloud` stub files. Download is triggered through File Provider, or explicitly with `brctl download` or `startDownloadingUbiquitousItem`. ([Eclectic Light, secondary source](https://eclecticlight.co/2024/03/18/how-icloud-drive-works-in-macos-sonoma/))
- **Google Drive for desktop**: in *Stream* mode files are fetched on demand, and the Drive app must be running and signed in for cached files to open. *Mirror* mode keeps full local copies. ([Google: stream and mirror](https://support.google.com/drive/answer/13401938?hl=en))
- **Dropbox** also has online-only files, which work the same way as OneDrive's.

**Implications:**

1. A snapshot that has become online-only only matters at *open* time, because the working copy is local. Before opening, read the snapshot fully (or request a download explicitly) and show a progress or "waiting for OneDrive" state. Never treat "file exists" as meaning "data is local".
2. Optionally pin the `.opentransorma/` folder: `attrib +p` or `CfSetPinState` on Windows, and on macOS tell the user to choose "Always keep on this device". Expect macOS to evict anyway under disk pressure.
3. *Stat* calls on placeholders may trigger downloads in some tools ([Cygwin report](https://sourceware.org/pipermail/cygwin/2024-March/255623.html)), so keep metadata polling of the Root Folder light.

## 3. Atomic write patterns

**Pattern (all OSes):**

1. Write the new content to `.opentransorma/library.db.tmp-<session>` in the **same directory** as the target, so both are on the same volume and inside the same sync root.
2. `fsync` the file. On macOS use `F_FULLFSYNC`. On Windows use `FlushFileBuffers`.
3. Rename it over the target.
4. On POSIX, `fsync` the directory.

**Rename semantics:**

- **POSIX (macOS, Linux):** `rename()` is atomic. A directory entry named *new* "shall remain visible to other threads throughout the renaming operation" and refers to either the old or the new file ([POSIX rename](https://pubs.opengroup.org/onlinepubs/9799919799/functions/rename.html)).
- **Windows:** `MoveFileEx(…, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)` replaces the target, and `WRITE_THROUGH` makes the call wait until the move is flushed ([MS Learn MoveFileEx](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexa)). `SetFileInformationByHandle(FileRenameInfo[Ex])` is the handle-based equivalent ([FILE_RENAME_INFO](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_rename_info)). Unlike POSIX, the replace **fails if another process holds the target open** without `FILE_SHARE_DELETE`, and a sync client uploading the previous snapshot can be that process. Retry with backoff for up to tens of seconds, and surface "Library save pending" if it keeps failing. *(Engineering knowledge; not stated on the cited page.)*
- **Sync clients** generally treat an atomic rename-over as a new version of the target, because editors such as Office save this way. Syncthing does the same thing itself when applying remote changes. Keep the temp file's name recognisable, and clean up orphan `*.tmp-*` files on open. A temp file can upload before it is renamed; that is harmless but wastes bandwidth.

**Producing the snapshot from the live SQLite working copy:**

- `VACUUM INTO '<tmp>'` produces "a consistent snapshot of the original database". With `synchronous` set to NORMAL or FULL it fsyncs the output. The target must not exist yet. If interrupted, the output "might be incomplete and corrupt", which is harmless because it is still a temp file ([lang_vacuum](https://www.sqlite.org/lang_vacuum.html)). The output is also compacted, which reduces upload size.
- Alternative: the online **backup API**, which also produces a consistent snapshot but restarts if another connection writes during the copy ([backup.html](https://www.sqlite.org/backup.html)). Prefer `VACUUM INTO` from the writer connection.
- After writing the temp file, open it, set `PRAGMA journal_mode=DELETE`, run `PRAGMA quick_check`, close it, fsync it, then rename. This guarantees the published file is a single-file, rollback-mode database. *(The `VACUUM INTO` docs do not say which journal mode the output inherits, so set it explicitly.)*
- Store a `meta` row in the snapshot: `library_id`, `generation` (incremented per snapshot), `parent_generation`, `writer_device_id`, `written_at`, `schema_version`.

**Size and cadence:** At 100k songs with cached tags, the database is probably tens of MB, and more once years of play events build up. This is an estimate, so measure once a schema exists. OneDrive and Google Drive re-upload whole changed files for non-Office types. Dropbox uploads changed blocks. So snapshot on close or suspend plus a ~10-minute timer while there are unsaved changes, not on every write. Per-device event files (§5) keep the large, fast-growing table out of the snapshot's hot path.

## 4. Cross-device lock design

A file in a synced folder **cannot provide true mutual exclusion**. Propagation is eventually consistent, can take seconds to hours, and stalls completely while a device is offline. The lock's job is to (a) warn in the normal case and (b) work together with lineage checks so that the failure case is *detected*, not silent.

**File:** `<Root>/.opentransorma/lock.json`, written with temp-and-rename:

```json
{ "library_id": "…", "device_id": "uuid-per-install", "device_name": "Dorian's MacBook",
  "session_id": "uuid-per-open", "pid": 1234, "acquired_at": "2026-12-04T10:00:00Z",
  "heartbeat_seq": 17, "heartbeat_at": "2026-12-04T10:45:00Z", "lease_seconds": 1800,
  "snapshot_generation": 42 }
```

**Acquire:**

1. Take an **OS-level local lock** on a file in app-data (`flock`, or `LockFileEx`) keyed by `library_id`. This stops two app instances on *the same* machine from opening the Library at once, and local OS locks are reliable.
2. Make sure `lock.json` and the snapshot are hydrated, then read `lock.json`. Also look for conflicted siblings: `lock*conflicted copy*`, `lock-<COMPUTER>.json`, `lock.sync-conflict-*`, `lock 2.json`. If any exist, treat the Library as contended and tell the user.
3. If there is no lock, the lock is ours (same `device_id`), or the lock was released (`"released": true`), write our lock. Then **wait briefly (~5–10 s) and re-read** to catch a race the sync client resolved in the meantime. Re-check for conflicted siblings.
4. If another device holds the lock, show: "Library is open on *Dorian's MacBook* (last heartbeat 10:45 by that machine's clock)". Offer **Open read-only**, **Wait**, or **Take over**. Take over is the user's decision; the app does not take over automatically.

**Heartbeat:** Rewrite the lock every ~5 minutes while the Library is open, incrementing `heartbeat_seq`. Each heartbeat re-uploads a tiny file. On clean close, write `"released": true` and remove it, or delete the file.

**Stale-lock detection and clock skew:**

- Don't decide staleness by comparing the remote `heartbeat_at` against the local clock alone, because device clocks can be minutes or hours apart. Instead, **watch whether `heartbeat_seq` advances**, measured on the local *monotonic* clock. If it hasn't changed for more than `lease_seconds` of local observation, call the lock *probably stale*.
- If `device_id` matches our own install (for example after a crash), the lock is ours. Reclaim it, optionally after checking that `pid` is not alive.
- Still show the remote wall-clock time to the user as a hint ("last seen ~3 h ago, by its own clock"), but never break a lock automatically on that basis.
- An offline device's lock looks stale to everyone else, which is exactly the dangerous case. That is why lineage (below) is required.

**Lineage check (the real safety net):**

- The local working copy records the `generation` of the snapshot it was loaded from or last wrote.
- Before each snapshot write, re-read the Root Folder snapshot's `meta`. If its `generation` is not the one we expect (because another device wrote after us), or if conflicted-copy siblings of the snapshot exist, **stop publishing** and tell the user: "This Library was changed on another device." Then offer to keep theirs, keep ours, or merge. Merge is cheap for append-only data; see §5.
- On open, if the local cached working copy has the same `library_id` and its generation is at least the snapshot's, reuse it for a fast start. If the snapshot is newer, replace the local copy. If the two have diverged, run the same flow as above.

## 5. Recommended layout

```
<Root Folder>/
  .opentransorma/
    library.db                 # snapshot, SQLite DELETE mode, atomic-rename only
    lock.json                  # lease, atomic-rename only
    events/<device-id>/2026-12.jsonl   # optional: per-device append-only play log
<app-data>/OpenTransorma/libraries/<library_id>/
    working.db (+ -wal, -shm)  # live SQLite, WAL mode
    local.lock                 # OS lock for same-machine exclusion
```

Per-device event files have exactly one writer each, so no sync client can conflict on them. Append-and-fsync does upload partial lines, so readers must ignore a trailing incomplete line. Fold them into the database on open and compact them periodically. If the lock ever fails, play history from both devices survives. Playlists and tag edits remain whole-snapshot, last-writer-wins, with a user prompt on divergence.

## 6. Risks

| Risk | Likelihood | Mitigation |
|---|---|---|
| Two devices open the Library while one is offline (the lock cannot help) | Medium (laptop on a plane) | Lineage check, conflicted-copy scan, per-device event logs, a user-driven resolve prompt |
| Windows rename-over fails because the sync client holds the old snapshot open | Medium | Retry with backoff, show "save pending", keep the working copy authoritative |
| Snapshot evicted to online-only; open stalls offline | Medium on macOS OneDrive or iCloud | Hydrate before open with a UI; pin the folder; fall back to the cached local working copy if `library_id` matches |
| Sync client uploads the snapshot halfway through a rename sequence | Low | Atomic rename means the client only ever sees whole files; `quick_check` on open; keep the previous snapshot as `library.prev.db` |
| Large snapshot re-uploads use bandwidth | Medium as events grow | Snapshot cadence; events in separate files; `VACUUM INTO` compaction |
| Clock skew misleads the stale-lock UI | Medium | Heartbeat-sequence observation on the monotonic clock; never auto-break |
| iCloud and Google Drive conflict naming not verified | n/a | Match by base-name prefix plus known suffix patterns; verify on real devices before release |
| User edits or opens `library.db` with another tool in place | Low | It's a valid SQLite file; we detect generation and checksum changes on open |

## Open items / gaps

- Measure actual database size at 100k songs once the schema exists, and tune snapshot cadence.
- Verify iCloud Drive and Google Drive conflict naming and rename-over behaviour on real devices.
- Confirm empirically what OneDrive on macOS (File Provider) does when the target is renamed-over while it is uploading the previous version.
- Decide whether the per-device event log is v1 or later. The base design works without it, but loses data when two devices diverge.
