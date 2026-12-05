-- Playlist import (docs/spec/scanning.md, "Playlist import").
--
-- One row per playlist file (.m3u/.m3u8) imported from the Root Folder. It outlives the
-- Playlist it created: a Playlist the user deleted is not imported again, because its
-- file isn't new. The fingerprint is the file as it was imported; when the file on disk
-- no longer matches it, `changed_at` is set and the Housekeeping Crate offers Re-import /
-- Keep mine. Nothing is re-imported automatically.
CREATE TABLE playlist_import (
    id             INTEGER PRIMARY KEY,
    root_folder_id INTEGER NOT NULL REFERENCES root_folder (id),
    -- The playlist file's path, relative to the Root Folder, with forward slashes.
    rel_path       TEXT    NOT NULL,
    playlist_id    BLOB    REFERENCES playlist (id) ON DELETE SET NULL,
    -- Fingerprint of the file as imported: size, modified time (Unix ms) and SHA-256.
    size           INTEGER NOT NULL,
    mtime          INTEGER NOT NULL,
    content_hash   BLOB    NOT NULL,
    imported_at    INTEGER NOT NULL,
    -- When a scan first found the file changed on disk; NULL while it matches.
    changed_at     INTEGER,
    UNIQUE (root_folder_id, rel_path)
);
CREATE INDEX playlist_import_playlist ON playlist_import (playlist_id);

-- Entries of an imported playlist file that matched no Song, for the Housekeeping Crate.
CREATE TABLE playlist_import_unresolved (
    import_id INTEGER NOT NULL REFERENCES playlist_import (id) ON DELETE CASCADE,
    -- Position among the file's entries, counted from 0.
    ord       INTEGER NOT NULL,
    -- The entry as written in the file.
    entry     TEXT    NOT NULL,
    PRIMARY KEY (import_id, ord)
) WITHOUT ROWID;
