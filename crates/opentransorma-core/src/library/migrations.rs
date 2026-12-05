//! Forward-only schema migrations, tracked in `PRAGMA user_version`.

use rusqlite::Connection;

/// Migration `i` takes the schema from version `i` to version `i + 1`.
const MIGRATIONS: &[&str] = &[
    include_str!("schema_v1.sql"),
    include_str!("migration_facets.sql"),
    include_str!("migration_playlist_import.sql"),
];

/// The schema version this build of the app writes.
pub const LATEST_VERSION: u32 = MIGRATIONS.len() as u32;

#[derive(Debug, thiserror::Error)]
pub enum MigrationError {
    #[error(
        "the Library was saved by a newer version of OpenTransorma (schema {found}, this app knows {LATEST_VERSION})"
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
            "unresolved_match",
            "playlist_import",
            "playlist_import_unresolved",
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
}
