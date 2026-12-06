//! The Housekeeping Crate's fixes. Every one refuses a read-only Library with
//! [`crate::library::LibraryError::ReadOnly`] before changing anything.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::items::{
    collect, parse_candidates, parse_unmatched_subject, parse_variant_subject, variant_key,
};
use super::{CHECKLIST_SETTING, CrateError, DEFAULT_CHECKLIST, ItemKind, VariantField};
use crate::app_data::now_ms;
use crate::facets::{self, Facet};
use crate::library::Library;
use crate::library::songs::{absolute_path, relative_path};
use crate::queue::SongId;
use crate::recordings::LinkUndo;
use crate::scan::{self, UnresolvedEntry, rules};
use crate::versions::VersionUndo;

// ---------------------------------------------------------------------------------------
// Dismissing

/// Dismisses an item ("this is fine"): it leaves the Crate until the data behind it
/// changes. Fails with [`CrateError::NoItem`] if the item is gone.
pub fn dismiss(library: &Library, kind: ItemKind, subject: &str) -> Result<(), CrateError> {
    library.require_read_write()?;
    let found = collect(library, kind)?
        .into_iter()
        .find(|f| f.item.subject == subject)
        .ok_or(CrateError::NoItem)?;
    let conn = library.conn();
    let fingerprint = found.basis.fingerprint(conn)?;
    conn.execute(
        "INSERT INTO crate_dismissal (kind, subject, fingerprint, dismissed_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (kind, subject) DO UPDATE
             SET fingerprint = excluded.fingerprint, dismissed_at = excluded.dismissed_at",
        params![kind.as_str(), subject, fingerprint, now_ms()],
    )?;
    Ok(())
}

/// Undoes a dismissal. Returns whether there was one.
pub fn undismiss(library: &Library, kind: ItemKind, subject: &str) -> Result<bool, CrateError> {
    library.require_read_write()?;
    let removed = library.conn().execute(
        "DELETE FROM crate_dismissal WHERE kind = ?1 AND subject = ?2",
        params![kind.as_str(), subject],
    )?;
    Ok(removed > 0)
}

// ---------------------------------------------------------------------------------------
// Added by hand

/// **Add to Housekeeping Crate…**: the Songs become items, with `note` (trimmed; may be
/// empty). A Song already there is added again: it comes back if dismissed, and keeps
/// its note unless a new one is given. Returns how many Songs were added.
pub fn add_by_hand(library: &Library, songs: &[SongId], note: &str) -> Result<usize, CrateError> {
    library.require_read_write()?;
    let note = note.trim();
    let tx = library.conn().unchecked_transaction()?;
    let now = now_ms();
    let mut added = 0;
    {
        let mut upsert = tx.prepare_cached(
            "INSERT INTO crate_note (song_id, note, added_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (song_id) DO UPDATE SET
                 note = CASE WHEN excluded.note = '' THEN note ELSE excluded.note END,
                 added_at = excluded.added_at",
        )?;
        let mut undismiss =
            tx.prepare_cached("DELETE FROM crate_dismissal WHERE kind = ?1 AND subject = ?2")?;
        let mut seen = HashSet::new();
        for &song in songs.iter().filter(|s| seen.insert(**s)) {
            require_song(&tx, song)?;
            upsert.execute(params![song.0.as_bytes(), note, now])?;
            undismiss.execute(params![ItemKind::ByHand.as_str(), song.0.to_string()])?;
            added += 1;
        }
    }
    tx.commit()?;
    Ok(added)
}

/// **Edit note** of a Song added by hand. Fails with [`CrateError::NoItem`] if it isn't
/// in the Crate.
pub fn set_note(library: &Library, song: SongId, note: &str) -> Result<(), CrateError> {
    library.require_read_write()?;
    let changed = library.conn().execute(
        "UPDATE crate_note SET note = ?2 WHERE song_id = ?1",
        params![song.0.as_bytes(), note.trim()],
    )?;
    if changed == 0 {
        return Err(CrateError::NoItem);
    }
    Ok(())
}

/// **Done**: Songs added by hand leave the Crate, notes and all. Returns how many were
/// there.
pub fn done_by_hand(library: &Library, songs: &[SongId]) -> Result<usize, CrateError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    let mut done = 0;
    {
        let mut delete = tx.prepare_cached("DELETE FROM crate_note WHERE song_id = ?1")?;
        for song in songs {
            done += delete.execute([song.0.as_bytes()])?;
        }
    }
    tx.commit()?;
    Ok(done)
}

// ---------------------------------------------------------------------------------------
// New

/// Marks Songs reviewed, so they leave New. Returns how many were New.
pub fn mark_reviewed(library: &Library, songs: &[SongId]) -> Result<usize, CrateError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    let now = now_ms();
    let mut changed = 0;
    {
        let mut set = tx.prepare_cached(
            "UPDATE song SET reviewed_at = ?2 WHERE id = ?1 AND reviewed_at IS NULL",
        )?;
        for song in songs {
            changed += set.execute(params![song.0.as_bytes(), now])?;
        }
    }
    tx.commit()?;
    Ok(changed)
}

/// Marks every New Song reviewed. Returns how many there were.
pub fn mark_all_reviewed(library: &Library) -> Result<usize, CrateError> {
    library.require_read_write()?;
    let changed = library.conn().execute(
        "UPDATE song SET reviewed_at = ?1 WHERE reviewed_at IS NULL",
        [now_ms()],
    )?;
    Ok(changed)
}

// ---------------------------------------------------------------------------------------
// Problems

/// Records a tag write the guard refused, for the Problems section. `fields` are the
/// fields the write tried to change. Returns the failure's id.
pub fn record_write_failure(
    library: &Library,
    song: SongId,
    fields: &[&str],
    reason: &str,
) -> Result<i64, CrateError> {
    library.require_read_write()?;
    let conn = library.conn();
    require_song(conn, song)?;
    conn.execute(
        "INSERT INTO write_failure (song_id, attempted_at, fields, reason)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            song.0.as_bytes(),
            now_ms(),
            serde_json::to_string(fields).unwrap_or_else(|_| "[]".into()),
            reason
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Forgets a Song's write failures, once a retry has written its Tags. Returns how many
/// there were.
pub fn clear_write_failures(library: &Library, song: SongId) -> Result<usize, CrateError> {
    library.require_read_write()?;
    Ok(library.conn().execute(
        "DELETE FROM write_failure WHERE song_id = ?1",
        [song.0.as_bytes()],
    )?)
}

// ---------------------------------------------------------------------------------------
// Missing Songs

/// **Relink…**: the Missing `song`'s file is the audio file at `path` (inside the Root
/// Folder). The Song keeps its id, so its Playlists and Plays.
///
/// If the file is already another Song (the scan made a new Song of it), that Song is
/// folded into `song`: `song` takes its path, Tags and file IDs, its Playlist entries
/// and Plays move to `song`, and it is deleted. Its Recording links, Separator
/// overrides and review state are dropped; `song`'s own are kept. Otherwise the file is
/// recorded as `song`'s and its Tags are marked for reading again.
///
/// `device_id` is this device's, for recording the file's ID.
pub fn relink(
    library: &Library,
    song: SongId,
    path: &Path,
    device_id: Uuid,
) -> Result<(), CrateError> {
    library.require_read_write()?;
    let root = library.root_folder().to_owned();
    let shown = path.display().to_string();
    let rel_path = relative_path(&root, path)
        .filter(|r| !r.is_empty())
        .ok_or_else(|| CrateError::NotInRootFolder(shown.clone()))?;
    if !is_library_audio(&rel_path) {
        return Err(CrateError::NotAudio(shown));
    }
    let meta = std::fs::symlink_metadata(absolute_path(&root, &rel_path)).map_err(|source| {
        CrateError::Io {
            path: shown.clone(),
            source,
        }
    })?;
    if !meta.is_file() {
        return Err(CrateError::NotAudio(shown));
    }
    let id = song.0.as_bytes().to_vec();
    let tx = library.conn().unchecked_transaction()?;
    require_missing(&tx, song)?;
    let other: Option<Vec<u8>> = tx
        .query_row(
            "SELECT id FROM song WHERE root_folder_id = (SELECT root_folder_id FROM song
                                                       WHERE id = ?1)
               AND rel_path = ?2
             ORDER BY status = 'present' DESC, first_seen_at LIMIT 1",
            params![id, rel_path],
            |r| r.get(0),
        )
        .optional()?;
    match other {
        Some(other) if other == id => return Err(CrateError::SameSong(shown)),
        Some(other) => fold_into(&tx, &other, &id)?,
        None => {
            tx.execute(
                "UPDATE song SET rel_path = ?2 WHERE id = ?1",
                params![id, rel_path],
            )?;
        }
    }
    tx.commit()?;
    // Records the file as the scan would: size, modified time, cloud-only flag and
    // this device's file ID; the Song is present again and its Tags are read again.
    scan::refresh(library, device_id, &[absolute_path(&root, &rel_path)])?;
    Ok(())
}

/// True for a root-relative path the scan would hold as a Song: an audio file, with no
/// hidden component and no package on the way.
fn is_library_audio(rel_path: &str) -> bool {
    let parts: Vec<&str> = rel_path.split('/').collect();
    let Some((name, folders)) = parts.split_last() else {
        return false;
    };
    rules::classify_file(name) == Some(rules::FileKind::Audio)
        && !rules::is_hidden_name(name)
        && !folders
            .iter()
            .any(|f| rules::is_hidden_name(f) || rules::is_package(f))
}

/// Moves Song `from`'s file, Tags, file IDs, Playlist entries, Plays and write failures
/// onto Song `into`, then deletes `from`, refreshing everything derived.
fn fold_into(conn: &Connection, from: &[u8], into: &[u8]) -> rusqlite::Result<()> {
    const COLUMNS: &str = "rel_path, status, size, mtime, audio_key, audio_key_version,
        is_cloud_only, tags_state, last_seen_at, codec, sample_rate, bit_depth, channels,
        duration_ms, id3_version, loudness_lufs, true_peak, title, album, album_artist,
        year, track_no, disc_no, is_compilation, isrc, unimportable_cause, unimportable_detail";
    conn.execute(
        &format!(
            "UPDATE song SET ({COLUMNS}) = (SELECT {COLUMNS} FROM song WHERE id = ?1) WHERE id = ?2"
        ),
        params![from, into],
    )?;
    conn.execute("DELETE FROM tag WHERE song_id = ?1", [into])?;
    conn.execute(
        "UPDATE tag SET song_id = ?2 WHERE song_id = ?1",
        [from, into],
    )?;
    conn.execute(
        "DELETE FROM song_file_id WHERE song_id = ?2
           AND device_id IN (SELECT device_id FROM song_file_id WHERE song_id = ?1)",
        [from, into],
    )?;
    conn.execute(
        "UPDATE song_file_id SET song_id = ?2 WHERE song_id = ?1",
        [from, into],
    )?;
    move_references(conn, from, into)?;
    delete(conn, &[from.to_vec()])?;
    crate::facets::derive_songs(conn, &[into.to_vec()])?;
    crate::recordings::regroup_songs(conn, &[into.to_vec()])
}

/// Points Song `from`'s Playlist entries, Plays, write failures, note added by hand and
/// version links at Song `into`.
fn move_references(conn: &Connection, from: &[u8], into: &[u8]) -> rusqlite::Result<usize> {
    let entries = conn.execute(
        "UPDATE playlist_entry SET song_id = ?2 WHERE song_id = ?1",
        [from, into],
    )?;
    conn.execute(
        "UPDATE play SET song_id = ?2 WHERE song_id = ?1",
        [from, into],
    )?;
    conn.execute(
        "UPDATE write_failure SET song_id = ?2 WHERE song_id = ?1",
        [from, into],
    )?;
    // A note added by hand moves too; if both Songs have one, the notes are joined.
    conn.execute(
        "INSERT INTO crate_note (song_id, note, added_at)
         SELECT ?2, note, added_at FROM crate_note WHERE song_id = ?1
         ON CONFLICT (song_id) DO UPDATE SET
             note = CASE
                 WHEN excluded.note = '' OR note = excluded.note THEN note
                 WHEN note = '' THEN excluded.note
                 ELSE note || ' · ' || excluded.note END,
             added_at = max(added_at, excluded.added_at)",
        [from, into],
    )?;
    conn.execute("DELETE FROM crate_note WHERE song_id = ?1", [from])?;
    crate::versions::move_links(conn, from, into)?;
    Ok(entries)
}

/// **Swap in another Song of the same Recording**: every Playlist entry (and Play) of
/// the Missing `song` moves to `replacement`, a copy of the same Recording that isn't
/// Missing, in the same positions; then `song` is removed. Returns how many Playlist
/// entries moved.
pub fn swap_in(library: &Library, song: SongId, replacement: SongId) -> Result<usize, CrateError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    require_missing(&tx, song)?;
    require_song(&tx, replacement)?;
    let same: bool = tx.query_row(
        "SELECT coalesce(s.recording_id = r.recording_id, 0)
                AND r.status <> 'missing' AND s.id <> r.id
         FROM song s, song r WHERE s.id = ?1 AND r.id = ?2",
        params![song.0.as_bytes(), replacement.0.as_bytes()],
        |r| r.get(0),
    )?;
    if !same {
        return Err(CrateError::NotSameRecording);
    }
    let moved = move_references(&tx, song.0.as_bytes(), replacement.0.as_bytes())?;
    delete(&tx, &[song.0.as_bytes().to_vec()])?;
    tx.commit()?;
    Ok(moved)
}

/// **Remove**: deletes Missing Songs from the Library. Their Playlist entries go (the
/// other entries close up), their Plays stay in Listening History with the names they
/// were played under. Returns how many were removed.
pub fn remove_missing(library: &Library, songs: &[SongId]) -> Result<usize, CrateError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    for &song in songs {
        require_missing(&tx, song)?;
    }
    let ids: Vec<Vec<u8>> = songs
        .iter()
        .map(|s| s.0.as_bytes().to_vec())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    delete(&tx, &ids)?;
    tx.commit()?;
    Ok(ids.len())
}

/// Deletes Songs through [`crate::facets::delete_songs`] (so Artists, Genres, Styles and
/// Albums are refreshed), closes up the Playlists that held them, and regroups the
/// Recordings they were in.
fn delete(conn: &Connection, ids: &[Vec<u8>]) -> rusqlite::Result<()> {
    let mut playlists: BTreeSet<Vec<u8>> = BTreeSet::new();
    let mut peers: BTreeSet<Vec<u8>> = BTreeSet::new();
    let mut recordings: BTreeSet<i64> = BTreeSet::new();
    {
        let mut held = conn
            .prepare_cached("SELECT DISTINCT playlist_id FROM playlist_entry WHERE song_id = ?1")?;
        let mut recording = conn.prepare_cached("SELECT recording_id FROM song WHERE id = ?1")?;
        let mut same = conn.prepare_cached("SELECT id FROM song WHERE recording_id = ?1")?;
        for id in ids {
            for p in held.query_map([id], |r| r.get(0))? {
                playlists.insert(p?);
            }
            let r: Option<Option<i64>> = recording.query_row([id], |r| r.get(0)).optional()?;
            if let Some(r) = r.flatten() {
                recordings.insert(r);
                for s in same.query_map([r], |r| r.get(0))? {
                    peers.insert(s?);
                }
            }
        }
    }
    for id in ids {
        peers.remove(id);
    }
    crate::facets::delete_songs(conn, ids)?;
    for playlist in &playlists {
        close_up(conn, playlist)?;
    }
    // Their Recording links went with them, which may regroup the other copies.
    let peers: Vec<Vec<u8>> = peers.into_iter().collect();
    crate::recordings::regroup_songs(conn, &peers)?;
    let mut orphan = conn.prepare_cached(
        "DELETE FROM recording WHERE id = ?1
           AND NOT EXISTS (SELECT 1 FROM song WHERE recording_id = ?1)",
    )?;
    for r in recordings {
        orphan.execute([r])?;
    }
    Ok(())
}

/// Renumbers a Playlist's entries 0, 1, 2… keeping their order.
fn close_up(conn: &Connection, playlist: &[u8]) -> rusqlite::Result<()> {
    let songs: Vec<Vec<u8>> = conn
        .prepare_cached("SELECT song_id FROM playlist_entry WHERE playlist_id = ?1 ORDER BY ord")?
        .query_map([playlist], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    conn.execute(
        "DELETE FROM playlist_entry WHERE playlist_id = ?1",
        [playlist],
    )?;
    let mut insert = conn.prepare_cached(
        "INSERT INTO playlist_entry (playlist_id, ord, song_id) VALUES (?1, ?2, ?3)",
    )?;
    for (ord, song) in songs.iter().enumerate() {
        insert.execute(params![playlist, ord as i64, song])?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Unresolved matches

/// **Pick the right match**: the file at `rel_path` that matched several Songs is
/// `song`'s. `song` takes the path and is present again (its Tags are read again); the
/// other candidates become Missing unless another unresolved file may still be theirs.
pub fn pick_match(
    library: &Library,
    rel_path: &str,
    song: SongId,
    device_id: Uuid,
) -> Result<(), CrateError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    let row: Option<(i64, String)> = tx
        .query_row(
            "SELECT id, candidate_song_ids FROM unresolved_match WHERE rel_path = ?1
             ORDER BY id LIMIT 1",
            [rel_path],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (row_id, ids) = row.ok_or(CrateError::NoItem)?;
    let candidates = parse_candidates(&ids);
    if !candidates.contains(&song) {
        return Err(CrateError::NotACandidate);
    }
    require_song(&tx, song)?;
    tx.execute("DELETE FROM unresolved_match WHERE id = ?1", [row_id])?;
    // `song` is settled: no other unresolved file is its any more.
    let others: Vec<(i64, String)> = tx
        .prepare("SELECT id, candidate_song_ids FROM unresolved_match")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut still_parked: HashSet<SongId> = HashSet::new();
    for (id, json) in others {
        let list = parse_candidates(&json);
        if !list.contains(&song) {
            still_parked.extend(list);
            continue;
        }
        let rest: Vec<SongId> = list.into_iter().filter(|s| *s != song).collect();
        if rest.is_empty() {
            tx.execute("DELETE FROM unresolved_match WHERE id = ?1", [id])?;
        } else {
            let hex: Vec<String> = rest.iter().map(|s| s.0.simple().to_string()).collect();
            tx.execute(
                "UPDATE unresolved_match SET candidate_song_ids = ?2 WHERE id = ?1",
                params![id, serde_json::to_string(&hex).unwrap_or_default()],
            )?;
            still_parked.extend(rest);
        }
    }
    {
        let mut missing = tx.prepare_cached(
            "UPDATE song SET status = 'missing' WHERE id = ?1 AND status = 'unresolved'",
        )?;
        for other in candidates.iter().filter(|c| **c != song) {
            if !still_parked.contains(other) {
                missing.execute([other.0.as_bytes()])?;
            }
        }
    }
    tx.execute(
        "UPDATE song SET rel_path = ?2 WHERE id = ?1",
        params![song.0.as_bytes(), rel_path],
    )?;
    tx.commit()?;
    let root = library.root_folder().to_owned();
    scan::refresh(library, device_id, &[absolute_path(&root, rel_path)])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Recording-link suggestions

/// **Accept** a Recording-link suggestion: the two Songs are one Recording. Returns
/// what **Undo** takes ([`crate::recordings::undo`]), which brings the suggestion back.
pub fn accept_link(library: &Library, song: SongId, other: SongId) -> Result<LinkUndo, CrateError> {
    library.require_read_write()?;
    Ok(crate::recordings::link(library, song, other)?)
}

/// **Reject** a Recording-link suggestion: the two Songs are different Recordings, and
/// the suggestion doesn't come back unless the decision is undone.
pub fn reject_link(library: &Library, song: SongId, other: SongId) -> Result<LinkUndo, CrateError> {
    library.require_read_write()?;
    Ok(crate::recordings::unlink(library, song, other)?)
}

/// **Undo** an Accept link, a Reject link or a Song page's Unlink: the decision is
/// forgotten and whatever it replaced comes back, so the grouping (and a suggestion)
/// is as it was.
pub fn undo_link(library: &Library, undo: &LinkUndo) -> Result<(), CrateError> {
    library.require_read_write()?;
    Ok(crate::recordings::undo(library, undo)?)
}

// ---------------------------------------------------------------------------------------
// Version links

/// **Accept** a version-link suggestion, or **Link a version…** on a Song page: one
/// Song is a version of the other's Recording. Returns what **Undo** takes.
pub fn accept_version(
    library: &Library,
    song: SongId,
    other: SongId,
) -> Result<VersionUndo, CrateError> {
    library.require_read_write()?;
    Ok(crate::versions::link(library, song, other)?)
}

/// **Reject** a version-link suggestion, or **Unlink** a version on a Song page: the two
/// Songs aren't versions of each other, and the pair isn't suggested again. Returns what
/// **Undo** takes.
pub fn reject_version(
    library: &Library,
    song: SongId,
    other: SongId,
) -> Result<VersionUndo, CrateError> {
    library.require_read_write()?;
    Ok(crate::versions::unlink(library, song, other)?)
}

/// **Undo** a version decision: whatever it replaced comes back.
pub fn undo_version(library: &Library, undo: &VersionUndo) -> Result<(), CrateError> {
    library.require_read_write()?;
    Ok(crate::versions::undo(library, undo)?)
}

// ---------------------------------------------------------------------------------------
// Imported playlist files changed on disk

/// What **Re-import** put in the Playlist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistReimport {
    /// Entries that became Playlist entries.
    pub entries: usize,
    /// Entries that matched no Song.
    pub unresolved: Vec<UnresolvedEntry>,
}

/// **Re-import**: the Playlist imported from the playlist file at `rel_path` gets the
/// file's entries, replacing its own (in-app edits included: the user chose this).
pub fn reimport_playlist(
    library: &Library,
    rel_path: &str,
) -> Result<PlaylistReimport, CrateError> {
    library.require_read_write()?;
    let import_id = import_id(library.conn(), rel_path)?;
    let file = scan::read_playlist_file(library.root_folder(), rel_path).map_err(|source| {
        CrateError::Io {
            path: rel_path.to_owned(),
            source,
        }
    })?;
    let tx = library.conn().unchecked_transaction()?;
    let scan::Reimported {
        entries,
        unresolved,
    } = scan::reimport(&tx, library.root_folder(), import_id, &file, now_ms())?
        .ok_or(CrateError::NoItem)?;
    tx.commit()?;
    Ok(PlaylistReimport {
        entries,
        unresolved,
    })
}

/// **Keep mine**: the Playlist stays as it is, and the file as it is now counts as
/// imported, so it is flagged again only if it changes again.
pub fn keep_my_playlist(library: &Library, rel_path: &str) -> Result<(), CrateError> {
    library.require_read_write()?;
    let import_id = import_id(library.conn(), rel_path)?;
    let file = scan::read_playlist_file(library.root_folder(), rel_path)
        .inspect_err(|e| log::debug!("keeping {rel_path} as imported without reading it: {e}"))
        .ok();
    let tx = library.conn().unchecked_transaction()?;
    if !scan::keep_mine(&tx, import_id, file.as_ref())? {
        return Err(CrateError::NoItem);
    }
    tx.commit()?;
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Playlist entries that matched no Song

/// The import and Playlist of an unmatched entry (by its subject), if it is still one.
fn unmatched_entry(conn: &Connection, subject: &str) -> Result<(i64, usize, Vec<u8>), CrateError> {
    let (rel_path, ord) = parse_unmatched_subject(subject).ok_or(CrateError::NoItem)?;
    let import = import_id(conn, rel_path)?;
    let playlist: Option<Vec<u8>> = conn
        .query_row(
            "SELECT i.playlist_id FROM playlist_import_unresolved u
             JOIN playlist_import i ON i.id = u.import_id
             JOIN playlist p ON p.id = i.playlist_id
             WHERE u.import_id = ?1 AND u.ord = ?2",
            params![import, ord as i64],
            |r| r.get(0),
        )
        .optional()?;
    Ok((import, ord, playlist.ok_or(CrateError::NoItem)?))
}

/// **Find…** for a playlist entry that matched no Song: `song` is what the entry meant.
/// It goes into the Playlist where the entry stood in the file (after the entries before
/// it that did match, as far as the Playlist still has them), and the entry leaves the
/// Crate. Returns the position it went to.
pub fn find_unmatched_entry(
    library: &Library,
    subject: &str,
    song: SongId,
) -> Result<usize, CrateError> {
    library.require_read_write()?;
    let tx = library.conn().unchecked_transaction()?;
    let (import, ord, playlist) = unmatched_entry(&tx, subject)?;
    require_song(&tx, song)?;
    // The file's entries before this one, less those that matched no Song.
    let unmatched_before: i64 = tx.query_row(
        "SELECT count(*) FROM playlist_import_unresolved WHERE import_id = ?1 AND ord < ?2",
        params![import, ord as i64],
        |r| r.get(0),
    )?;
    let mut songs: Vec<Vec<u8>> = tx
        .prepare_cached("SELECT song_id FROM playlist_entry WHERE playlist_id = ?1 ORDER BY ord")?
        .query_map([&playlist], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let at = ord
        .saturating_sub(usize::try_from(unmatched_before).unwrap_or(0))
        .min(songs.len());
    songs.insert(at, song.0.as_bytes().to_vec());
    tx.execute(
        "DELETE FROM playlist_entry WHERE playlist_id = ?1",
        [&playlist],
    )?;
    {
        let mut insert = tx.prepare_cached(
            "INSERT INTO playlist_entry (playlist_id, ord, song_id) VALUES (?1, ?2, ?3)",
        )?;
        for (i, s) in songs.iter().enumerate() {
            insert.execute(params![playlist, i as i64, s])?;
        }
    }
    tx.execute(
        "DELETE FROM playlist_import_unresolved WHERE import_id = ?1 AND ord = ?2",
        params![import, ord as i64],
    )?;
    tx.commit()?;
    Ok(at)
}

/// **Remove entry**: forgets a playlist entry that matched no Song. The Playlist is
/// unchanged (the entry was never in it).
pub fn remove_unmatched_entry(library: &Library, subject: &str) -> Result<(), CrateError> {
    library.require_read_write()?;
    let conn = library.conn();
    let (import, ord, _) = unmatched_entry(conn, subject)?;
    conn.execute(
        "DELETE FROM playlist_import_unresolved WHERE import_id = ?1 AND ord = ?2",
        params![import, ord as i64],
    )?;
    Ok(())
}

fn import_id(conn: &Connection, rel_path: &str) -> Result<i64, CrateError> {
    conn.query_row(
        "SELECT id FROM playlist_import
         WHERE rel_path = ?1 AND root_folder_id = (SELECT min(id) FROM root_folder)",
        [rel_path],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(CrateError::NoItem)
}

// ---------------------------------------------------------------------------------------
// Tag gaps

/// The Library's tag-gap checklist, in order.
pub fn gap_checklist(library: &Library) -> Result<Vec<String>, CrateError> {
    Ok(checklist_in(library.conn())?)
}

pub(super) fn checklist_in(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT value FROM library_setting WHERE key = ?1",
            [CHECKLIST_SETTING],
            |r| r.get(0),
        )
        .optional()?;
    Ok(stored
        .and_then(|json| serde_json::from_str::<Vec<String>>(&json).ok())
        .unwrap_or_else(|| DEFAULT_CHECKLIST.iter().map(|f| (*f).to_owned()).collect()))
}

/// Replaces the tag-gap checklist. Field names are Tag fields (`STYLE`, `BPM`…) plus
/// `TITLE`, `YEAR` and `COVER`; they are stored upper case, without duplicates.
pub fn set_gap_checklist(library: &Library, fields: &[&str]) -> Result<(), CrateError> {
    library.require_read_write()?;
    let mut list: Vec<String> = Vec::new();
    for field in fields {
        let field = field.trim().to_uppercase();
        if field.is_empty() || field.chars().any(char::is_control) {
            return Err(CrateError::BadField(field));
        }
        if !list.contains(&field) {
            list.push(field);
        }
    }
    library.conn().execute(
        "INSERT INTO library_setting (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![
            CHECKLIST_SETTING,
            serde_json::to_string(&list).unwrap_or_else(|_| "[]".into())
        ],
    )?;
    Ok(())
}

/// The Songs a spelling-variant item covers (its subject from [`super::items`]), for
/// **Pick the spelling to keep**, which writes the chosen spelling to all of them
/// through the tag editor.
pub fn variant_songs(library: &Library, subject: &str) -> Result<Vec<SongId>, CrateError> {
    let (field, key) = parse_variant_subject(subject).ok_or(CrateError::NoItem)?;
    let conn = library.conn();
    let mut out = Vec::new();
    match field {
        VariantField::Album => {
            let mut stmt = conn.prepare(
                "SELECT id, album_key, album FROM song
                 WHERE album_key IS NOT NULL AND album IS NOT NULL ORDER BY rel_path, id",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let album_key: String = r.get(1)?;
                let album: String = r.get(2)?;
                let artist = album_key.split('\u{1f}').next().unwrap_or("");
                if format!("{}\u{1f}{}", variant_key(artist), variant_key(&album)) == key
                    && let Some(id) = super::song_id(&r.get::<_, Vec<u8>>(0)?)
                {
                    out.push(id);
                }
            }
        }
        _ => {
            let mut stmt = conn.prepare(
                "SELECT DISTINCT f.song_id, f.value, s.rel_path FROM song_facet f
                 JOIN song s ON s.id = f.song_id
                 WHERE f.facet = ?1 ORDER BY s.rel_path, s.id",
            )?;
            let mut rows = stmt.query([field.as_str()])?;
            let mut seen = HashSet::new();
            while let Some(r) = rows.next()? {
                let value: String = r.get(1)?;
                if variant_key(&value) == key
                    && let Some(id) = super::song_id(&r.get::<_, Vec<u8>>(0)?)
                    && seen.insert(id)
                {
                    out.push(id);
                }
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------
// Suspicious separators

/// Where **Split on this** adds the joiner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SplitScope {
    /// To the Library's Separators for the field.
    Library,
    /// To this Song's own Separators for the field (starting from the Library's).
    Song { song: SongId },
}

/// **Split on this**: `joiner` becomes a Separator of the field feeding `facet`, for the
/// Library or for one Song; the Songs are derived again.
pub fn split_on(
    library: &Library,
    facet: Facet,
    joiner: &str,
    scope: SplitScope,
) -> Result<(), CrateError> {
    library.require_read_write()?;
    if joiner.trim().is_empty() {
        return Err(CrateError::BadField(joiner.to_owned()));
    }
    let field = facets::facet_field(library, facet)?;
    let library_list = facets::separators(library, &field)?;
    let add = |mut list: Vec<String>| {
        if !list.iter().any(|s| s == joiner) {
            list.push(joiner.to_owned());
        }
        list
    };
    match scope {
        SplitScope::Library => {
            let list = add(library_list);
            let refs: Vec<&str> = list.iter().map(String::as_str).collect();
            facets::set_separators(library, &field, &refs)?;
        }
        SplitScope::Song { song } => {
            require_song(library.conn(), song)?;
            let own = facets::song_separators(library, song, &field)?.unwrap_or(library_list);
            let list = add(own);
            let refs: Vec<&str> = list.iter().map(String::as_str).collect();
            facets::set_song_separators(library, song, &field, Some(&refs))?;
        }
    }
    Ok(())
}

/// **Never split**: `value` becomes a Split Exception, so it is kept whole (and no longer
/// flagged).
pub fn never_split(library: &Library, facet: Facet, value: &str) -> Result<(), CrateError> {
    library.require_read_write()?;
    let field = facets::facet_field(library, facet)?;
    facets::add_split_exception(library, &field, value)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------

fn require_song(conn: &Connection, song: SongId) -> Result<(), CrateError> {
    conn.query_row(
        "SELECT 1 FROM song WHERE id = ?1",
        [song.0.as_bytes()],
        |_| Ok(()),
    )
    .optional()?
    .ok_or(CrateError::UnknownSong(song.0))
}

fn require_missing(conn: &Connection, song: SongId) -> Result<(), CrateError> {
    let status: Option<String> = conn
        .query_row(
            "SELECT status FROM song WHERE id = ?1",
            [song.0.as_bytes()],
            |r| r.get(0),
        )
        .optional()?;
    match status.as_deref() {
        None => Err(CrateError::UnknownSong(song.0)),
        Some("missing") => Ok(()),
        Some(_) => Err(CrateError::NotMissing),
    }
}
