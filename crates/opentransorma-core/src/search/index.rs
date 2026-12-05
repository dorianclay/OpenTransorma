//! Keeping `song_search` in step with `song` and `song_facet`.
//!
//! Each Song with anything to search by has one document; `search_doc` says which Song
//! a document is. A Song with no title, Album, Artists, Genres or Styles (its Tags not
//! read yet, say) has none.

use rusqlite::{Connection, OptionalExtension, params};

use super::search_text;

/// A Song's document: one string per column, each value [`search_text`]-folded and
/// on its own line.
#[derive(Debug, Default)]
struct Doc {
    title: String,
    artists: Vec<String>,
    album: String,
    genres: Vec<String>,
    styles: Vec<String>,
}

impl Doc {
    fn new(title: Option<&str>, album: Option<&str>) -> Self {
        Self {
            title: search_text(title.unwrap_or_default()),
            album: search_text(album.unwrap_or_default()),
            ..Self::default()
        }
    }

    /// Adds a Facet value (already folded, as `song_facet.value_key`). A name that is
    /// both an Artist and the Album Artist counts once.
    fn add_facet(&mut self, facet: &str, value_key: &str) {
        let list = match facet {
            "artist" | "album_artist" => &mut self.artists,
            "genre" => &mut self.genres,
            "style" => &mut self.styles,
            _ => return,
        };
        let value = search_text(value_key);
        if !value.is_empty() && !list.contains(&value) {
            list.push(value);
        }
    }

    fn is_empty(&self) -> bool {
        self.title.is_empty()
            && self.album.is_empty()
            && self.artists.is_empty()
            && self.genres.is_empty()
            && self.styles.is_empty()
    }

    fn insert(&self, conn: &Connection, doc: i64) -> rusqlite::Result<()> {
        conn.prepare_cached(
            "INSERT INTO song_search (rowid, title, artists, album, genres, styles)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![
            doc,
            self.title,
            self.artists.join("\n"),
            self.album,
            self.genres.join("\n"),
            self.styles.join("\n"),
        ])?;
        Ok(())
    }
}

/// Whether this database has the search index yet. A Library being migrated re-derives
/// its Facets before the migration that adds the index; that one then builds it.
fn has_index(conn: &Connection) -> rusqlite::Result<bool> {
    conn.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'song_search')",
    )?
    .query_row([], |r| r.get(0))
}

/// Brings the documents of these Songs up to date, inside the caller's transaction.
/// Songs that no longer exist leave the index.
pub(crate) fn index_songs(conn: &Connection, song_ids: &[Vec<u8>]) -> rusqlite::Result<()> {
    if song_ids.is_empty() || !has_index(conn)? {
        return Ok(());
    }
    let mut find_doc = conn.prepare_cached("SELECT doc FROM search_doc WHERE song_id = ?1")?;
    let mut remove = conn.prepare_cached("DELETE FROM song_search WHERE rowid = ?1")?;
    let mut forget = conn.prepare_cached("DELETE FROM search_doc WHERE doc = ?1")?;
    let mut add_doc = conn.prepare_cached("INSERT INTO search_doc (song_id) VALUES (?1)")?;
    let mut song = conn.prepare_cached("SELECT title, album FROM song WHERE id = ?1")?;
    let mut facets = conn.prepare_cached(
        "SELECT facet, value_key FROM song_facet WHERE song_id = ?1 ORDER BY facet DESC, ord",
    )?;
    for id in song_ids {
        let old: Option<i64> = find_doc.query_row([id], |r| r.get(0)).optional()?;
        if let Some(doc) = old {
            remove.execute([doc])?;
        }
        let new = song
            .query_row([id], |r| {
                Ok(Doc::new(
                    r.get::<_, Option<String>>(0)?.as_deref(),
                    r.get::<_, Option<String>>(1)?.as_deref(),
                ))
            })
            .optional()?;
        let Some(mut new) = new else {
            if let Some(doc) = old {
                forget.execute([doc])?;
            }
            continue;
        };
        let rows = facets.query_map([id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (facet, key) = row?;
            new.add_facet(&facet, &key);
        }
        match (old, new.is_empty()) {
            (Some(doc), true) => {
                forget.execute([doc])?;
            }
            (None, true) => {}
            (Some(doc), false) => new.insert(conn, doc)?,
            (None, false) => {
                add_doc.execute([id])?;
                new.insert(conn, conn.last_insert_rowid())?;
            }
        }
    }
    Ok(())
}

/// Builds the whole index again, inside the caller's transaction.
pub(crate) fn rebuild(conn: &Connection) -> rusqlite::Result<()> {
    if !has_index(conn)? {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO song_search (song_search) VALUES ('delete-all')",
        [],
    )?;
    conn.execute("DELETE FROM search_doc", [])?;
    {
        // Songs in id order, each followed by its Facet values (Artists before Album
        // Artists, then in order).
        let mut stmt = conn.prepare(
            "SELECT s.id, s.title, s.album, f.facet, f.value_key
             FROM song AS s LEFT JOIN song_facet AS f ON f.song_id = s.id
             ORDER BY s.id, f.facet DESC, f.ord",
        )?;
        let mut rows = stmt.query([])?;
        let mut current: Option<(Vec<u8>, Doc)> = None;
        while let Some(row) = rows.next()? {
            let id: Vec<u8> = row.get(0)?;
            if current.as_ref().is_none_or(|(c, _)| *c != id) {
                if let Some((done, doc)) = current.take() {
                    add(conn, &done, &doc)?;
                }
                let doc = Doc::new(
                    row.get::<_, Option<String>>(1)?.as_deref(),
                    row.get::<_, Option<String>>(2)?.as_deref(),
                );
                current = Some((id, doc));
            }
            if let (Some(facet), Some(key)) = (
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ) && let Some((_, doc)) = current.as_mut()
            {
                doc.add_facet(&facet, &key);
            }
        }
        if let Some((done, doc)) = current {
            add(conn, &done, &doc)?;
        }
    }
    // One b-tree instead of many small segments: smaller, and faster to query.
    conn.execute(
        "INSERT INTO song_search (song_search) VALUES ('optimize')",
        [],
    )?;
    Ok(())
}

fn add(conn: &Connection, song_id: &[u8], doc: &Doc) -> rusqlite::Result<()> {
    if doc.is_empty() {
        return Ok(());
    }
    conn.prepare_cached("INSERT INTO search_doc (song_id) VALUES (?1)")?
        .execute([song_id])?;
    doc.insert(conn, conn.last_insert_rowid())
}
