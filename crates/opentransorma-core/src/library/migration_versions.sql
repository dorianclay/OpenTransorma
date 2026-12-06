-- Version links (#129, docs/spec/library-database.md: version_link): a Song marked as
-- another version (remix, edit, live, acoustic…) of another Song's Recording, without
-- merging the two Recordings. One decision per pair of Songs, the smaller Song id
-- first: `link`, or `unlink` (rejected, or unlinked by hand). Stored by Song, like
-- `recording_link`, because Recording ids are derived; read through the Songs' current
-- Recordings. Removing a Song removes its decisions.
CREATE TABLE version_link (
    song_id       BLOB    NOT NULL REFERENCES song (id) ON DELETE CASCADE,
    other_song_id BLOB    NOT NULL REFERENCES song (id) ON DELETE CASCADE,
    kind          TEXT    NOT NULL CHECK (kind IN ('link', 'unlink')),
    decided_at    INTEGER NOT NULL,
    PRIMARY KEY (song_id, other_song_id),
    CHECK (song_id <> other_song_id)
) WITHOUT ROWID;
CREATE INDEX version_link_other ON version_link (other_song_id);
