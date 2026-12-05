-- Library Database schema v1. See docs/spec/library-database.md.
--
-- Conventions:
-- - Times are Unix milliseconds, UTC (INTEGER).
-- - Stored records (Songs, Playlists, Playlist folders, Plays, artwork) are keyed by a
--   UUID stored as a 16-byte BLOB, the same on every device, so references need no
--   translation when diverged copies are merged. New ids are UUID v7 (time-ordered), so
--   inserts append to the index instead of landing at random.
-- - Derived tables are rebuildable at any time and hold no truth.

-- One row: this Library's identity and Snapshot generation.
CREATE TABLE meta (
    singleton         INTEGER PRIMARY KEY CHECK (singleton = 1),
    library_id        BLOB    NOT NULL,
    generation        INTEGER NOT NULL DEFAULT 0,
    parent_generation INTEGER,
    writer_device_id  BLOB,
    written_at        INTEGER,
    schema_version    INTEGER NOT NULL
);

-- v1 allows exactly one Root Folder; the table lets more be added later without a migration.
-- Its location on disk is per device, in libraries.json.
CREATE TABLE root_folder (
    id    INTEGER PRIMARY KEY,
    label TEXT    NOT NULL
);

CREATE TABLE recording (
    id INTEGER PRIMARY KEY
);

CREATE TABLE song (
    id                BLOB    NOT NULL PRIMARY KEY CHECK (length(id) = 16),
    root_folder_id    INTEGER NOT NULL REFERENCES root_folder (id),
    rel_path          TEXT    NOT NULL,
    status            TEXT    NOT NULL DEFAULT 'present'
                      CHECK (status IN ('present', 'missing', 'unresolved', 'unimportable')),
    -- Identity signals
    size              INTEGER,
    mtime             INTEGER,
    audio_key         BLOB,
    audio_key_version INTEGER,
    is_cloud_only     INTEGER NOT NULL DEFAULT 0,
    tags_state        TEXT    NOT NULL DEFAULT 'pending'
                      CHECK (tags_state IN ('read', 'pending', 'stale')),
    first_seen_at     INTEGER NOT NULL,
    last_seen_at      INTEGER NOT NULL,
    reviewed_at       INTEGER,
    -- Audio properties
    codec             TEXT,
    sample_rate       INTEGER,
    bit_depth         INTEGER,
    channels          INTEGER,
    duration_ms       INTEGER,
    id3_version       TEXT,
    -- Loudness, measured when the file has no ReplayGain; never written to the file
    loudness_lufs     REAL,
    true_peak         REAL,
    -- Facet fields copied from the tags
    title             TEXT,
    album             TEXT,
    album_artist      TEXT,
    year              INTEGER,
    track_no          INTEGER,
    disc_no           INTEGER,
    is_compilation    INTEGER NOT NULL DEFAULT 0,
    isrc              TEXT,
    -- Derived
    recording_id      INTEGER REFERENCES recording (id) ON DELETE SET NULL
);
CREATE INDEX song_path ON song (root_folder_id, rel_path);
CREATE INDEX song_audio_key ON song (audio_key);
CREATE INDEX song_isrc ON song (isrc);

-- File IDs differ between devices, so each device records its own.
CREATE TABLE song_file_id (
    song_id   BLOB    NOT NULL REFERENCES song (id) ON DELETE CASCADE,
    device_id BLOB    NOT NULL,
    file_id   BLOB    NOT NULL,
    PRIMARY KEY (device_id, file_id)
) WITHOUT ROWID;
CREATE INDEX song_file_id_song ON song_file_id (song_id);

-- Tag cache: every text tag. Binary payloads (DJ Data, pictures, GEOB) are never cached.
CREATE TABLE tag (
    song_id      BLOB    NOT NULL REFERENCES song (id) ON DELETE CASCADE,
    field        TEXT    NOT NULL,
    ord          INTEGER NOT NULL,
    value        TEXT    NOT NULL,
    native_multi INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (song_id, field, ord)
) WITHOUT ROWID;

-- User decisions about splitting multi-value fields.
CREATE TABLE separator_default (
    field     TEXT    NOT NULL,
    ord       INTEGER NOT NULL,
    separator TEXT    NOT NULL,
    PRIMARY KEY (field, ord)
) WITHOUT ROWID;

CREATE TABLE separator_override (
    song_id   BLOB    NOT NULL REFERENCES song (id) ON DELETE CASCADE,
    field     TEXT    NOT NULL,
    separator TEXT    NOT NULL,
    PRIMARY KEY (song_id, field, separator)
) WITHOUT ROWID;

CREATE TABLE split_exception (
    field TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (field, value)
) WITHOUT ROWID;

-- Derived Facets and their entities.
CREATE TABLE song_facet (
    song_id   BLOB    NOT NULL REFERENCES song (id) ON DELETE CASCADE,
    facet     TEXT    NOT NULL CHECK (facet IN ('artist', 'album_artist', 'genre', 'style')),
    ord       INTEGER NOT NULL,
    value_key TEXT    NOT NULL,
    value     TEXT    NOT NULL,
    PRIMARY KEY (song_id, facet, ord)
) WITHOUT ROWID;
CREATE INDEX song_facet_value ON song_facet (facet, value_key);

CREATE TABLE artist (key TEXT PRIMARY KEY, name TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE genre  (key TEXT PRIMARY KEY, name TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE style  (key TEXT PRIMARY KEY, name TEXT NOT NULL) WITHOUT ROWID;

-- key = folded Album Artist + folded Album title. Compilations use "Various Artists".
CREATE TABLE album (
    key            TEXT    PRIMARY KEY,
    title          TEXT    NOT NULL,
    album_artist   TEXT    NOT NULL,
    is_compilation INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;

-- The user's link/unlink overrides on top of automatic Recording grouping.
CREATE TABLE recording_link (
    song_id       BLOB    NOT NULL REFERENCES song (id) ON DELETE CASCADE,
    other_song_id BLOB    NOT NULL REFERENCES song (id) ON DELETE CASCADE,
    kind          TEXT    NOT NULL CHECK (kind IN ('link', 'unlink')),
    decided_at    INTEGER NOT NULL,
    PRIMARY KEY (song_id, other_song_id),
    CHECK (song_id <> other_song_id)
) WITHOUT ROWID;

CREATE TABLE playlist_folder (
    id        BLOB    NOT NULL PRIMARY KEY CHECK (length(id) = 16),
    parent_id BLOB    REFERENCES playlist_folder (id),
    name      TEXT    NOT NULL,
    ord       INTEGER NOT NULL
);

CREATE TABLE playlist (
    id             BLOB    NOT NULL PRIMARY KEY CHECK (length(id) = 16),
    folder_id      BLOB    REFERENCES playlist_folder (id),
    name           TEXT    NOT NULL,
    ord            INTEGER NOT NULL,
    -- 'user' or 'imported:<rel_path>'
    source         TEXT    NOT NULL DEFAULT 'user',
    kind           TEXT    NOT NULL DEFAULT 'manual' CHECK (kind IN ('manual', 'smart')),
    rules          TEXT,
    -- The hand order saved by "Apply this order": a JSON array of Song ids (hex).
    previous_order TEXT
);

-- Entries point at the Song, not the Recording.
CREATE TABLE playlist_entry (
    playlist_id BLOB    NOT NULL REFERENCES playlist (id) ON DELETE CASCADE,
    ord         INTEGER NOT NULL,
    song_id     BLOB    NOT NULL REFERENCES song (id) ON DELETE CASCADE,
    PRIMARY KEY (playlist_id, ord)
) WITHOUT ROWID;
CREATE INDEX playlist_entry_song ON playlist_entry (song_id);

-- The folded view of the per-device Play event logs. Names are copied at play time, so
-- history survives tag edits and Song removal.
CREATE TABLE play (
    id            BLOB    NOT NULL PRIMARY KEY CHECK (length(id) = 16),
    song_id       BLOB    REFERENCES song (id) ON DELETE SET NULL,
    started_at    INTEGER NOT NULL,
    tz_offset_min INTEGER NOT NULL,
    played_ms     INTEGER NOT NULL,
    duration_ms   INTEGER NOT NULL,
    device_id     BLOB    NOT NULL,
    artist        TEXT,
    title         TEXT,
    album         TEXT,
    album_artist  TEXT
);
CREATE INDEX play_song ON play (song_id, started_at);
CREATE INDEX play_started ON play (started_at);

-- Artwork files beside the music. Embedded covers are read from the files, not stored.
-- media_type allows PDFs so scanned booklets fit later (hook H2).
CREATE TABLE artwork (
    id             BLOB    NOT NULL PRIMARY KEY CHECK (length(id) = 16),
    album_key      TEXT,
    root_folder_id INTEGER NOT NULL REFERENCES root_folder (id),
    rel_path       TEXT    NOT NULL,
    kind           TEXT    NOT NULL CHECK (kind IN ('cover', 'back', 'leaflet', 'disc', 'other')),
    ord            INTEGER NOT NULL DEFAULT 0,
    media_type     TEXT    NOT NULL
                   CHECK (media_type LIKE 'image/_%' OR media_type = 'application/pdf')
);
CREATE INDEX artwork_album ON artwork (album_key);

-- Per-Library settings. Per-device settings live in device.json, never here.
CREATE TABLE library_setting (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;

-- Housekeeping Crate (docs/spec/housekeeping-crate.md).
CREATE TABLE crate_dismissal (
    kind         TEXT    NOT NULL,
    subject      TEXT    NOT NULL,
    fingerprint  BLOB    NOT NULL,
    dismissed_at INTEGER NOT NULL,
    PRIMARY KEY (kind, subject)
) WITHOUT ROWID;

CREATE TABLE write_failure (
    id           INTEGER PRIMARY KEY,
    song_id      BLOB    NOT NULL REFERENCES song (id) ON DELETE CASCADE,
    attempted_at INTEGER NOT NULL,
    -- JSON array of tag fields
    fields       TEXT    NOT NULL,
    reason       TEXT    NOT NULL
);

CREATE TABLE unresolved_match (
    id                 INTEGER PRIMARY KEY,
    root_folder_id     INTEGER NOT NULL REFERENCES root_folder (id),
    rel_path           TEXT    NOT NULL,
    size               INTEGER NOT NULL,
    mtime              INTEGER NOT NULL,
    file_id            BLOB,
    -- JSON array of Song ids (hex)
    candidate_song_ids TEXT    NOT NULL
);
