-- Online lookup of missing Tags and covers (crate::lookup, docs/spec/metadata-lookup.md).
--
-- `lookup_song`: when each Song was last looked up (or found to need nothing), and the
-- file's size and modified time then. A Song whose file changed since (so its Tags may
-- have) is looked up again, and its suggestions are hidden until it is.
CREATE TABLE lookup_song (
    song_id       BLOB    PRIMARY KEY REFERENCES song (id) ON DELETE CASCADE,
    size          INTEGER,
    mtime         INTEGER,
    checked_at    INTEGER NOT NULL,
    -- nothing_missing | too_little | not_found | low_confidence | matched
    outcome       TEXT    NOT NULL,
    -- Genre, Style or a cover were still missing and Discogs wasn't asked (no token):
    -- looked up again once a token is set.
    needs_discogs INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;

-- One suggested value per Song and field (editor names: TITLE, ARTIST, ALBUM,
-- ALBUMARTIST, DATE, TRACKNUMBER, DISCNUMBER, GENRE, STYLE, COVER). `current` and
-- `suggested` are JSON arrays of values; a COVER suggestion's one value is the image's
-- SHA-256 (the image itself is kept in this device's lookup cache, not here).
CREATE TABLE lookup_suggestion (
    id            INTEGER PRIMARY KEY,
    song_id       BLOB    NOT NULL REFERENCES song (id) ON DELETE CASCADE,
    field         TEXT    NOT NULL,
    ord           INTEGER NOT NULL,
    current       TEXT    NOT NULL,
    suggested     TEXT    NOT NULL,
    -- musicbrainz | coverartarchive | discogs
    source        TEXT    NOT NULL,
    release_id    TEXT    NOT NULL,
    release_title TEXT    NOT NULL,
    confidence    REAL    NOT NULL,
    media_type    TEXT,
    found_at      INTEGER NOT NULL,
    UNIQUE (song_id, field)
);

-- A dismissed suggestion: that value is never offered again for that Song and field.
CREATE TABLE lookup_dismissal (
    song_id      BLOB    NOT NULL REFERENCES song (id) ON DELETE CASCADE,
    field        TEXT    NOT NULL,
    suggested    TEXT    NOT NULL,
    dismissed_at INTEGER NOT NULL,
    PRIMARY KEY (song_id, field, suggested)
) WITHOUT ROWID;
