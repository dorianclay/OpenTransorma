//! What the right sidebar shows about the Song playing now (issue #7, "Right
//! sidebar"): its Artists, Album, Genres and Styles as jump-links, its Tags, its file,
//! and the artwork embedded in it.

use std::path::Path;

use lofty::config::ParseOptions;
use lofty::file::TaggedFileExt;
use lofty::picture::PictureType;
use lofty::probe::Probe;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::library::Library;
use crate::library::songs::{self, SongRow};
use crate::queue::SongId;

/// A Song with everything the now-playing panel links to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SongDetails {
    pub song: SongRow,
    /// Its Artists, in Tag order, each named the way its Artist page is.
    pub artists: Vec<String>,
    /// The Album it belongs to; `None` for Singles & Loose Tracks.
    pub album: Option<AlbumRef>,
    pub genres: Vec<String>,
    pub styles: Vec<String>,
    /// Every cached Tag field with its values, by field name.
    pub tags: Vec<TagField>,
}

/// An Album, as its page is addressed: by Album Artist and title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumRef {
    pub title: String,
    pub album_artist: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagField {
    pub field: String,
    pub values: Vec<String>,
}

/// The Album a Song belongs to; `None` for Singles & Loose Tracks (or an unknown Song).
pub fn song_album(conn: &Connection, id: SongId) -> rusqlite::Result<Option<AlbumRef>> {
    conn.prepare_cached(
        "SELECT a.title, a.album_artist FROM song s JOIN album a ON a.key = s.album_key
         WHERE s.id = ?1",
    )?
    .query_row([id.0.as_bytes()], |r| {
        Ok(AlbumRef {
            title: r.get(0)?,
            album_artist: r.get(1)?,
        })
    })
    .optional()
}

/// One Song's details, or `None` if it isn't in the Library.
pub fn song_details(library: &Library, id: SongId) -> rusqlite::Result<Option<SongDetails>> {
    let Some(song) = songs::song(library, id)? else {
        return Ok(None);
    };
    let conn = library.conn();
    let key = id.0.as_bytes();

    // Each value named the way its entity is (the most-used spelling).
    let facet = |facet: &str, table: &str| -> rusqlite::Result<Vec<String>> {
        conn.prepare(&format!(
            "SELECT coalesce((SELECT name FROM {table} WHERE {table}.key = sf.value_key), sf.value)
             FROM song_facet sf WHERE sf.song_id = ?1 AND sf.facet = ?2 ORDER BY sf.ord"
        ))?
        .query_map(params![key, facet], |r| r.get(0))?
        .collect()
    };
    let artists = facet("artist", "artist")?;
    let genres = facet("genre", "genre")?;
    let styles = facet("style", "style")?;

    let album = song_album(conn, id)?;

    let mut tags: Vec<TagField> = Vec::new();
    let mut stmt =
        conn.prepare("SELECT field, value FROM tag WHERE song_id = ?1 ORDER BY field, ord")?;
    let rows = stmt.query_map([key], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (field, value) = row?;
        match tags.last_mut() {
            Some(last) if last.field == field => last.values.push(value),
            _ => tags.push(TagField {
                field,
                values: vec![value],
            }),
        }
    }

    Ok(Some(SongDetails {
        song,
        artists,
        album,
        genres,
        styles,
        tags,
    }))
}

/// Artwork embedded in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artwork {
    /// Such as `image/jpeg`, when the file says.
    pub mime_type: Option<String>,
    pub data: Vec<u8>,
}

/// The artwork embedded in the file at `path`: the front cover, else the first
/// picture. `None` when it has none or can't be read. Reads only the Tags.
pub fn embedded_artwork(path: &Path) -> Option<Artwork> {
    let file = Probe::open(path)
        .ok()?
        .options(ParseOptions::new().read_properties(false))
        .guess_file_type()
        .ok()?
        .read()
        .ok()?;
    let pictures = || file.tags().iter().flat_map(|t| t.pictures());
    let picture = pictures()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures().next())?;
    Some(Artwork {
        mime_type: picture.mime_type().map(|m| m.as_str().to_owned()),
        data: picture.data().to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use lofty::config::WriteOptions;
    use lofty::picture::{MimeType, Picture};
    use lofty::prelude::*;
    use lofty::tag::{Tag, TagType};
    use uuid::Uuid;

    use super::*;
    use crate::app_data::AppData;
    use crate::tags::tests::tone;

    fn library(dir: &Path) -> Library {
        let app = AppData::at(dir.join("app-data"));
        let music = dir.join("Music");
        std::fs::create_dir(&music).unwrap();
        Library::create(&app, &music).unwrap()
    }

    /// Records a Song with `tags` and derives its Facets and Album, as the tag readers do.
    fn add(library: &Library, tags: &[(&str, &[&str])]) -> SongId {
        let id = Uuid::now_v7();
        let first = |field: &str| {
            tags.iter()
                .find(|(f, _)| *f == field)
                .map(|(_, v)| v[0].to_owned())
        };
        let conn = library.conn();
        conn.execute(
            "INSERT INTO song (id, root_folder_id, rel_path, tags_state, first_seen_at,
                               last_seen_at, title, album, album_artist)
             VALUES (?1, 1, 'Music/a.flac', 'read', 0, 0, ?2, ?3, ?4)",
            params![
                id.as_bytes(),
                first("TITLE"),
                first("ALBUM"),
                first("ALBUMARTIST")
            ],
        )
        .unwrap();
        for (field, values) in tags {
            for (ord, value) in values.iter().enumerate() {
                conn.execute(
                    "INSERT INTO tag (song_id, field, ord, value) VALUES (?1, ?2, ?3, ?4)",
                    params![id.as_bytes(), field, ord as i64, value],
                )
                .unwrap();
            }
        }
        crate::facets::derive_songs(conn, &[id.as_bytes().to_vec()]).unwrap();
        SongId(id)
    }

    #[test]
    fn details_name_the_artists_album_genres_styles_and_tags() {
        let dir = tempfile::tempdir().unwrap();
        let library = library(dir.path());
        let id = add(
            &library,
            &[
                ("TITLE", &["Von dutch"]),
                ("ARTIST", &["Charli xcx, Billie Eilish"]),
                ("ALBUM", &["Brat"]),
                ("ALBUMARTIST", &["Charli xcx"]),
                ("GENRE", &["Pop / Electronic"]),
                ("STYLE", &["Hyperpop"]),
            ],
        );

        let details = song_details(&library, id).unwrap().unwrap();
        assert_eq!(details.song.title.as_deref(), Some("Von dutch"));
        assert_eq!(details.artists, ["Charli xcx", "Billie Eilish"]);
        assert_eq!(
            details.album,
            Some(AlbumRef {
                title: "Brat".into(),
                album_artist: "Charli xcx".into()
            })
        );
        assert_eq!(details.genres, ["Pop", "Electronic"]);
        assert_eq!(details.styles, ["Hyperpop"]);
        let fields: Vec<&str> = details.tags.iter().map(|t| t.field.as_str()).collect();
        assert_eq!(
            fields,
            ["ALBUM", "ALBUMARTIST", "ARTIST", "GENRE", "STYLE", "TITLE"]
        );
    }

    #[test]
    fn a_loose_track_has_no_album_and_an_unknown_song_no_details() {
        let dir = tempfile::tempdir().unwrap();
        let library = library(dir.path());
        let id = add(&library, &[("ARTIST", &["Solo"]), ("TITLE", &["One"])]);

        let details = song_details(&library, id).unwrap().unwrap();
        assert_eq!(details.album, None);
        assert!(details.genres.is_empty());
        assert_eq!(song_details(&library, SongId(Uuid::nil())).unwrap(), None);
    }

    #[test]
    fn reads_the_front_cover_from_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = tone("tone.flac", dir.path(), "song.flac");
        assert_eq!(embedded_artwork(&path), None);

        let mut tag = Tag::new(TagType::VorbisComments);
        let back = Picture::unchecked(vec![1, 2, 3])
            .pic_type(PictureType::CoverBack)
            .mime_type(MimeType::Png)
            .build();
        let front = Picture::unchecked(vec![4, 5, 6])
            .pic_type(PictureType::CoverFront)
            .mime_type(MimeType::Jpeg)
            .build();
        tag.push_picture(back);
        tag.push_picture(front);
        tag.save_to_path(&path, WriteOptions::default()).unwrap();

        assert_eq!(
            embedded_artwork(&path),
            Some(Artwork {
                mime_type: Some("image/jpeg".into()),
                data: vec![4, 5, 6],
            })
        );
        assert_eq!(embedded_artwork(&dir.path().join("gone.flac")), None);
    }
}
