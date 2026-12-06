-- Songs the user put in the Housekeeping Crate by hand (#110), each with an optional
-- note on what to address ("wrong year"). The item stays until the user marks it done
-- (the row is deleted) or dismisses it. Like Plays, it follows the Song through a
-- Relink or Swap in (crate::housekeeping); removing the Song removes it.
CREATE TABLE crate_note (
    song_id  BLOB    PRIMARY KEY REFERENCES song (id) ON DELETE CASCADE,
    note     TEXT    NOT NULL DEFAULT '',
    added_at INTEGER NOT NULL
) WITHOUT ROWID;
