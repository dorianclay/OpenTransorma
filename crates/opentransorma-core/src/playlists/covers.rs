//! Artwork for the Playlists tab's cards (docs/spec/playlists.md): the cover Songs of
//! the first different Albums in each Playlist, for a collage.
//!
//! - A Playlist's Albums are taken in hand order; a Song with no Album counts as one of
//!   its own. An Album stands in with its usual cover Song, the one its tile uses (its
//!   first local Song by disc and track), so the cards share artwork with the grids.
//! - Only Songs whose artwork may be read count: present and not cloud-only. Reading a
//!   cloud-only or Missing file would download it or fail, so an Album with no local
//!   Song is skipped and the next one is looked at.
//! - Cheap for thousands of Playlists: the UI asks only for the cards in view, and each
//!   Playlist is read in order only until [`COVERS`] Albums are found, at most
//!   [`LOOKED_AT`] entries.

use std::collections::HashSet;

use rusqlite::OptionalExtension;
use serde::Serialize;

use super::{PlaylistError, PlaylistId};
use crate::library::Library;
use crate::library::songs::song_id;
use crate::queue::SongId;

/// How many covers a card shows (a 2×2 collage).
pub const COVERS: usize = 4;
/// How many of a Playlist's entries are looked at, at most, to find its covers.
const LOOKED_AT: i64 = 500;
/// How many Playlists one call answers for, at most.
pub const MAX_PLAYLISTS: usize = 500;

/// A Playlist's cover Songs, in the order its Albums first appear.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistCovers {
    pub id: PlaylistId,
    pub covers: Vec<SongId>,
}

/// Up to [`COVERS`] cover Songs for each of `ids` (the first [`MAX_PLAYLISTS`]); a
/// Playlist that no longer exists is left out.
pub fn playlist_covers(
    library: &Library,
    ids: &[PlaylistId],
) -> Result<Vec<PlaylistCovers>, PlaylistError> {
    let conn = library.conn();
    let mut exists = conn.prepare_cached("SELECT 1 FROM playlist WHERE id = ?1")?;
    let mut entries = conn.prepare_cached(
        "SELECT song.id, song.album_key,
                song.status = 'present' AND NOT song.is_cloud_only
         FROM playlist_entry e JOIN song ON song.id = e.song_id
         WHERE e.playlist_id = ?1 AND song.tags_state <> 'pending'
         ORDER BY e.ord LIMIT ?2",
    )?;
    // The Album tile's cover Song, kept only when its artwork may be read.
    let mut album_cover = conn.prepare_cached(
        "SELECT id, status = 'present' AND NOT is_cloud_only FROM song
         WHERE album_key = ?1 AND tags_state <> 'pending'
         ORDER BY (status = 'present' AND NOT is_cloud_only) DESC,
                  disc_no IS NULL, disc_no, track_no IS NULL, track_no, rel_path
         LIMIT 1",
    )?;

    let mut out = Vec::new();
    for &id in ids.iter().take(MAX_PLAYLISTS) {
        let key = id.0.as_bytes();
        if exists.query_row([key], |_| Ok(())).optional()?.is_none() {
            continue;
        }
        let mut covers = Vec::new();
        let mut seen = HashSet::new();
        let mut rows = entries.query(rusqlite::params![key, LOOKED_AT])?;
        while covers.len() < COVERS {
            let Some(row) = rows.next()? else { break };
            let song: Vec<u8> = row.get(0)?;
            let album: Option<String> = row.get(1)?;
            let readable: bool = row.get(2)?;
            let cover = match album {
                Some(album) => {
                    if !seen.insert(album.clone()) {
                        continue;
                    }
                    album_cover
                        .query_row([&album], |r| {
                            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, bool>(1)?))
                        })
                        .optional()?
                        .filter(|(_, readable)| *readable)
                        .map(|(id, _)| id)
                }
                // A Song with no Album is one of its own.
                None => readable.then_some(song),
            };
            if let Some(cover) = cover {
                let cover = song_id(cover)?;
                if !covers.contains(&cover) {
                    covers.push(cover);
                }
            }
        }
        out.push(PlaylistCovers { id, covers });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use rusqlite::params;
    use uuid::Uuid;

    use super::*;
    use crate::app_data::AppData;
    use crate::playlists::create_playlist;

    struct Fixture {
        _dir: tempfile::TempDir,
        library: Library,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let app = AppData::at(dir.path().join("app-data"));
        let music = dir.path().join("Music");
        std::fs::create_dir(&music).unwrap();
        let library = Library::create(&app, &music).unwrap();
        Fixture { _dir: dir, library }
    }

    impl Fixture {
        /// A Song on `album` (or none) at `track`, read, present and local unless said.
        fn song(&self, album: Option<&str>, track: i64, status: &str, cloud: bool) -> SongId {
            let id = Uuid::now_v7();
            self.library
                .conn()
                .execute(
                    "INSERT INTO song (id, root_folder_id, rel_path, status, is_cloud_only,
                                       tags_state, album_key, track_no, first_seen_at,
                                       last_seen_at)
                     VALUES (?1, 1, ?2, ?3, ?4, 'read', ?5, ?6, 0, 0)",
                    params![
                        id.as_bytes(),
                        format!("{id}.flac"),
                        status,
                        cloud,
                        album,
                        track
                    ],
                )
                .unwrap();
            SongId(id)
        }

        fn local(&self, album: Option<&str>, track: i64) -> SongId {
            self.song(album, track, "present", false)
        }

        fn playlist(&self, songs: &[SongId]) -> PlaylistId {
            create_playlist(&self.library, None, "P", songs).unwrap()
        }

        fn covers(&self, id: PlaylistId) -> Vec<SongId> {
            let found = playlist_covers(&self.library, &[id]).unwrap();
            assert_eq!(found.len(), 1);
            found.into_iter().next().unwrap().covers
        }
    }

    #[test]
    fn covers_are_the_first_four_different_albums_by_their_tile_cover() {
        let f = fixture();
        let a1 = f.local(Some("a"), 1);
        let a2 = f.local(Some("a"), 2);
        let b1 = f.local(Some("b"), 1);
        let c1 = f.local(Some("c"), 1);
        let d1 = f.local(Some("d"), 1);
        let e1 = f.local(Some("e"), 1);
        // Album a is reached through its second Song, but shows its first.
        let p = f.playlist(&[a2, b1, a1, c1, b1, d1, e1]);
        assert_eq!(f.covers(p), vec![a1, b1, c1, d1]);
    }

    #[test]
    fn never_a_cloud_only_or_missing_file() {
        let f = fixture();
        let cloud = f.song(Some("cloud"), 1, "present", true);
        let missing = f.song(Some("gone"), 1, "missing", false);
        // Album x's first track is cloud-only, so its local second track stands in.
        let x_cloud = f.song(Some("x"), 1, "present", true);
        let x_local = f.local(Some("x"), 2);
        let loose_cloud = f.song(None, 0, "present", true);
        let loose = f.local(None, 0);
        let p = f.playlist(&[cloud, missing, loose_cloud, x_cloud, loose]);
        assert_eq!(f.covers(p), vec![x_local, loose]);
    }

    #[test]
    fn empty_and_unknown_playlists() {
        let f = fixture();
        let empty = f.playlist(&[]);
        let gone = PlaylistId(Uuid::now_v7());
        let found = playlist_covers(&f.library, &[gone, empty]).unwrap();
        assert_eq!(
            found,
            vec![PlaylistCovers {
                id: empty,
                covers: vec![]
            }]
        );
    }

    #[test]
    fn songs_whose_tags_are_not_read_yet_are_skipped() {
        let f = fixture();
        let pending = f.local(Some("p"), 1);
        f.library
            .conn()
            .execute(
                "UPDATE song SET tags_state = 'pending' WHERE id = ?1",
                [pending.0.as_bytes()],
            )
            .unwrap();
        let b = f.local(Some("b"), 1);
        assert_eq!(f.covers(f.playlist(&[pending, b])), vec![b]);
    }
}
