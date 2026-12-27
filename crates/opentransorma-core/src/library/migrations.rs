//! Forward-only schema migrations, tracked in `PRAGMA user_version`.

use rusqlite::Connection;

/// Migration `i` takes the schema from version `i` to version `i + 1`.
const MIGRATIONS: &[&str] = &[
    include_str!("schema_v1.sql"),
    include_str!("migration_facets.sql"),
    include_str!("migration_playlist_import.sql"),
    include_str!("migration_plays.sql"),
    RECORDINGS_MIGRATION,
    SEARCH_MIGRATION,
    HOUSEKEEPING_MIGRATION,
    TAG_EDITOR_MIGRATION,
    COMPLETIONS_MIGRATION,
    CRATE_NOTES_MIGRATION,
    LOOKUP_MIGRATION,
    UNIMPORTABLE_MIGRATION,
    VERSIONS_MIGRATION,
    PLAY_ARTISTS_MIGRATION,
];

/// Adds what Recording grouping needs. A Library migrated across it already has Tags,
/// so its Songs are grouped into Recordings right away.
const RECORDINGS_MIGRATION: &str = include_str!("migration_recordings.sql");

/// The migration that adds the search index. A Library migrated across it gets its
/// index built right away. Found by content, so it needs no renumbering.
const SEARCH_MIGRATION: &str = include_str!("migration_search.sql");

/// What the Housekeeping Crate needs: when the first scan ran, for "New". Found by
/// content, like [`SEARCH_MIGRATION`].
const HOUSEKEEPING_MIGRATION: &str = include_str!("migration_housekeeping.sql");

/// What the tag editor needs: the edit a failed write tried, for **Retry write**. Found
/// by content, like [`SEARCH_MIGRATION`].
const TAG_EDITOR_MIGRATION: &str = include_str!("migration_tag_editor.sql");

/// An index for the tag editor's completions. Found by content, like
/// [`SEARCH_MIGRATION`].
const COMPLETIONS_MIGRATION: &str = include_str!("migration_completions.sql");

/// Songs added to the Housekeeping Crate by hand, with a note. Found by content, like
/// [`SEARCH_MIGRATION`].
const CRATE_NOTES_MIGRATION: &str = include_str!("migration_crate_notes.sql");
/// What online lookup stores: suggestions, dismissals and when each Song was looked up.
/// Found by content, like [`SEARCH_MIGRATION`].
const LOOKUP_MIGRATION: &str = include_str!("migration_lookup.sql");
/// Why each Unimportable Song can't be imported; Songs already Unimportable are read
/// again. Found by content, like [`SEARCH_MIGRATION`].
const UNIMPORTABLE_MIGRATION: &str = include_str!("migration_unimportable.sql");
/// Version links: a Song marked as another version of another Recording. Found by
/// content, like [`SEARCH_MIGRATION`].
const VERSIONS_MIGRATION: &str = include_str!("migration_versions.sql");
/// Each Play's Artists, one by one. Found by content, like [`SEARCH_MIGRATION`].
const PLAY_ARTISTS_MIGRATION: &str = include_str!("migration_play_artists.sql");

/// The version `migration_facets.sql` brings the schema to. A Library migrated across
/// it already has Tags, so its Facets and Albums are derived right away.
const FACETS_VERSION: u32 = 2;

/// The schema version this build of the app writes.
pub const LATEST_VERSION: u32 = MIGRATIONS.len() as u32;

#[derive(Debug, thiserror::Error)]
pub enum MigrationError {
    #[error(
        "the library was saved by a newer version of OpenTransorma (schema {found}, this app knows {LATEST_VERSION})"
    )]
    NewerSchema { found: u32 },
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// Reads the schema version of an open database.
pub fn schema_version(conn: &Connection) -> rusqlite::Result<u32> {
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
}

/// Brings the database up to [`LATEST_VERSION`], one migration per transaction.
/// Refuses a database from a newer app rather than touching it.
pub fn migrate(conn: &mut Connection) -> Result<(), MigrationError> {
    let found = schema_version(conn)?;
    if found > LATEST_VERSION {
        return Err(MigrationError::NewerSchema { found });
    }
    for (from, sql) in MIGRATIONS.iter().enumerate().skip(found as usize) {
        let to = from as u32 + 1;
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        if to == FACETS_VERSION && found > 0 {
            crate::facets::rederive_all_in(&tx)?;
        }
        if *sql == RECORDINGS_MIGRATION && found > 0 {
            crate::recordings::regroup_all_in(&tx)?;
        }
        if *sql == SEARCH_MIGRATION && found > 0 {
            crate::search::rebuild(&tx)?;
        }
        tx.pragma_update(None, "user_version", to)?;
        // `meta` mirrors the version so it is visible without PRAGMAs; it may be empty
        // until the Library's identity is written.
        tx.execute("UPDATE meta SET schema_version = ?1", [to])?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_with_tags_gets_its_facets_when_migrated() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        conn.execute_batch(
            "INSERT INTO root_folder (id, label) VALUES (1, 'Music');
             INSERT INTO song (id, root_folder_id, rel_path, first_seen_at, last_seen_at,
                               tags_state, album)
                 VALUES (x'00000000000000000000000000000001', 1, 'a.mp3', 0, 0, 'read',
                         'Album of the Year');
             INSERT INTO tag (song_id, field, ord, value)
                 VALUES (x'00000000000000000000000000000001', 'ARTIST', 0, 'A, B');",
        )
        .unwrap();

        migrate(&mut conn).unwrap();

        let artists: i64 = conn
            .query_row(
                "SELECT count(*) FROM song_facet WHERE facet = 'artist'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(artists, 2);
        let album_key: Option<String> = conn
            .query_row("SELECT album_key FROM song", [], |r| r.get(0))
            .unwrap();
        assert!(album_key.is_some());
    }

    #[test]
    fn a_library_with_isrcs_gets_its_recordings_when_migrated() {
        let mut conn = Connection::open_in_memory().unwrap();
        let before = MIGRATIONS
            .iter()
            .position(|sql| *sql == RECORDINGS_MIGRATION)
            .unwrap();
        for sql in &MIGRATIONS[..before] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", before as u32)
            .unwrap();
        conn.execute_batch(
            "INSERT INTO root_folder (id, label) VALUES (1, 'Music');
             INSERT INTO song (id, root_folder_id, rel_path, first_seen_at, last_seen_at,
                               tags_state, isrc)
                 VALUES (x'00000000000000000000000000000001', 1, 'a.mp3', 0, 0, 'read',
                         'GB-AHT-24-00001'),
                        (x'00000000000000000000000000000002', 1, 'b.mp3', 0, 0, 'read',
                         'gbaht2400001');",
        )
        .unwrap();

        migrate(&mut conn).unwrap();

        let recordings: Vec<Option<i64>> = conn
            .prepare("SELECT recording_id FROM song ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(recordings[0].is_some());
        assert_eq!(recordings[0], recordings[1]);
    }

    #[test]
    fn a_library_with_songs_gets_its_search_index_when_migrated() {
        let before = MIGRATIONS
            .iter()
            .position(|m| *m == SEARCH_MIGRATION)
            .unwrap();
        let mut conn = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..before] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", before as u32)
            .unwrap();
        conn.execute_batch(
            "INSERT INTO root_folder (id, label) VALUES (1, 'Music');
             INSERT INTO song (id, root_folder_id, rel_path, first_seen_at, last_seen_at,
                               tags_state, title)
                 VALUES (x'00000000000000000000000000000001', 1, 'a.mp3', 0, 0, 'read',
                         'Journée');
             INSERT INTO tag (song_id, field, ord, value)
                 VALUES (x'00000000000000000000000000000001', 'ARTIST', 0, '2LØT');",
        )
        .unwrap();
        crate::facets::rederive_all_in(&conn).unwrap();

        migrate(&mut conn).unwrap();

        for query in ["journee", "2lot"] {
            let found = crate::search::search_in(&conn, query, 10).unwrap();
            assert_eq!(found.songs.len(), 1, "{query}");
        }
    }

    fn table_names(conn: &Connection) -> Vec<String> {
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn a_scanned_library_keeps_its_first_scan_time_when_migrated() {
        let before = MIGRATIONS
            .iter()
            .position(|m| *m == HOUSEKEEPING_MIGRATION)
            .unwrap();
        let mut conn = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..before] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", before as u32)
            .unwrap();
        conn.execute_batch(
            "INSERT INTO root_folder (id, label) VALUES (1, 'Music');
             INSERT INTO song (id, root_folder_id, rel_path, first_seen_at, last_seen_at)
                 VALUES (x'00000000000000000000000000000001', 1, 'a.mp3', 500, 500),
                        (x'00000000000000000000000000000002', 1, 'b.mp3', 900, 900);",
        )
        .unwrap();

        migrate(&mut conn).unwrap();

        let first: String = conn
            .query_row(
                "SELECT value FROM library_setting WHERE key = 'crate.first_scan_at'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(first, "500");
    }

    #[test]
    fn migrates_an_empty_database_to_the_latest_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();

        assert_eq!(schema_version(&conn).unwrap(), LATEST_VERSION);
        let tables = table_names(&conn);
        for expected in [
            "meta",
            "root_folder",
            "song",
            "song_file_id",
            "tag",
            "separator_default",
            "separator_override",
            "split_exception",
            "song_facet",
            "artist",
            "album",
            "genre",
            "style",
            "recording",
            "recording_link",
            "playlist_folder",
            "playlist",
            "playlist_entry",
            "play",
            "artwork",
            "library_setting",
            "crate_dismissal",
            "write_failure",
            "crate_note",
            "unresolved_match",
            "playlist_import",
            "playlist_import_unresolved",
            "play_event_file",
            "lookup_song",
            "lookup_suggestion",
            "lookup_dismissal",
            "version_link",
        ] {
            assert!(
                tables.iter().any(|t| t == expected),
                "missing table {expected}"
            );
        }
        let check: String = conn
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(check, "ok");
    }

    #[test]
    fn migrating_twice_changes_nothing() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        migrate(&mut conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), LATEST_VERSION);
    }

    #[test]
    fn refuses_a_database_from_a_newer_app() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", LATEST_VERSION + 1)
            .unwrap();
        assert!(matches!(
            migrate(&mut conn),
            Err(MigrationError::NewerSchema { found }) if found == LATEST_VERSION + 1
        ));
    }

    #[test]
    fn unimportable_songs_are_read_again_when_migrated() {
        let mut conn = Connection::open_in_memory().unwrap();
        let before = MIGRATIONS
            .iter()
            .position(|sql| *sql == UNIMPORTABLE_MIGRATION)
            .unwrap();
        for sql in &MIGRATIONS[..before] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", before as u32)
            .unwrap();
        conn.execute_batch(
            "INSERT INTO root_folder (id, label) VALUES (1, 'Music');
             INSERT INTO song (id, root_folder_id, rel_path, first_seen_at, last_seen_at,
                               status, tags_state)
                 VALUES (x'00000000000000000000000000000001', 1, 'a.mp3', 0, 0,
                         'unimportable', 'read'),
                        (x'00000000000000000000000000000002', 1, 'b.mp3', 0, 0,
                         'present', 'read');",
        )
        .unwrap();

        migrate(&mut conn).unwrap();

        let states: Vec<(String, Option<String>)> = conn
            .prepare("SELECT tags_state, unimportable_cause FROM song ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            states,
            [("stale".to_owned(), None), ("read".to_owned(), None)]
        );
    }

    #[test]
    fn listening_history_is_kept_when_plays_get_their_artists() {
        let before = MIGRATIONS
            .iter()
            .position(|m| *m == PLAY_ARTISTS_MIGRATION)
            .unwrap();
        let mut conn = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..before] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", before as u32)
            .unwrap();
        conn.execute_batch(
            "INSERT INTO play (id, song_id, started_at, tz_offset_min, played_ms,
                               duration_ms, device_id, artist, title)
                 VALUES (x'00000000000000000000000000000001', NULL, 5, 60, 100, 200, x'01',
                         'Band, Guest', 'Song');",
        )
        .unwrap();

        migrate(&mut conn).unwrap();

        let play: (i64, i64, String, String, Option<String>) = conn
            .query_row(
                "SELECT started_at, played_ms, artist, title, artists FROM play",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert_eq!(play, (5, 100, "Band, Guest".into(), "Song".into(), None));
    }
}
