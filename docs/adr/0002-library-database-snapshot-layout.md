# The Library Database is a snapshot, not a live database

The Library Database has to travel with the Root Folder. That folder is often synced by OneDrive, iCloud, Dropbox or Syncthing, and none of the stores we considered can be safely used live inside a synced folder: SQLite in either journal mode, LMDB and DuckDB all fail there. So the app works on a live SQLite copy in app-data, and publishes a single-file Snapshot into `.opentransorma/library.db` by atomic rename (on close or suspend, and every ~10 minutes while there are unsaved changes). One device at a time is enforced by a heartbeat lease (`lock.json`), with Snapshot generation numbers to detect the divergence the lease can't prevent. Plays are also appended to per-device event files, so Listening History never conflicts. Do not "simplify" this into opening `library.db` directly: that is the configuration that corrupts.

## Consequences

- Up to ~10 minutes of non-Play changes can exist only on one device if the app is killed mid-session. They are still safe in the working copy and are published on next open.
- Two devices editing while one is offline is detected and handed to the user (keep theirs, keep ours, or merge), not prevented.
