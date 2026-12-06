//! Matching files to Songs (docs/spec/scanning.md, "Matching files to Songs").
//!
//! A [`scan`](super::scan) first matches every file by its root-relative path. The files
//! left over (at paths no Song has) are then matched against the Songs left over (not
//! seen at their path), in order:
//!
//! 1. the same file ID on this device;
//! 2. the same size, modified time and extension;
//! 3. the same audio key, for local files, if any Song left over has one.
//!
//! A rule that finds exactly one Song decides. When rule 2 finds several, the audio key
//! may still single one out; otherwise the file is **unresolved** and the Housekeeping
//! Crate decides. A Song that two files both match is unresolved too: the scanner never
//! guesses. A file that matches nothing becomes a new Song; a Song that matches nothing
//! becomes Missing.
//!
//! Rule 3 reads the file (at most 256 KiB of it), so the scan only computes a new file's
//! audio key when a Song left over has a key to compare it with, and never for a
//! cloud-only file. A file the scan couldn't key (cloud-only, or a Song gone missing
//! before its Tags were read) is caught later by [`relink_by_audio_key`], when the tag
//! readers compute its key: a brand-new Song whose audio is that of exactly one Missing
//! Song is folded into it.

use std::collections::HashMap;

use rusqlite::{Transaction, params};

use super::FoundFile;
use crate::audio_key::{AUDIO_KEY_VERSION, AudioKey};

/// A Song not seen at its path in this scan: it may have moved.
#[derive(Debug, Clone)]
pub(super) struct Candidate {
    pub id: Vec<u8>,
    pub rel_path: String,
    pub size: Option<i64>,
    pub mtime: Option<i64>,
    /// Only a key of the current [`AUDIO_KEY_VERSION`].
    pub audio_key: Option<AudioKey>,
    /// This device's file ID for the Song.
    pub file_id: Option<Vec<u8>>,
}

/// What a file left over from path matching is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Verdict {
    /// The candidate at this index, moved or renamed.
    Moved(usize),
    /// Matches several candidates (or shares one with another file).
    Unresolved(Vec<usize>),
    New,
}

fn extension(rel_path: &str) -> Option<String> {
    let name = rel_path.rsplit('/').next()?;
    let (_, ext) = name.rsplit_once('.')?;
    Some(ext.to_ascii_lowercase())
}

/// Matches `files` (at paths no Song has) against `candidates` (Songs not seen at
/// their path). `key_of` computes a file's audio key; it is only called when a key
/// could decide, and may return `None` (cloud-only, unreadable).
pub(super) fn match_files(
    files: &[&FoundFile],
    candidates: &[Candidate],
    key_of: &mut dyn FnMut(&FoundFile) -> Option<AudioKey>,
) -> Vec<Verdict> {
    let mut verdicts = vec![Verdict::New; files.len()];

    // 1. This device's file ID.
    let by_file_id: HashMap<&[u8], usize> = candidates
        .iter()
        .enumerate()
        .filter_map(|(i, c)| Some((c.file_id.as_deref()?, i)))
        .collect();
    for (verdict, file) in verdicts.iter_mut().zip(files) {
        if let Some(&i) = file
            .file_id
            .as_ref()
            .and_then(|id| by_file_id.get(id.as_bytes()))
        {
            *verdict = Verdict::Moved(i);
        }
    }
    let taken = settle(&mut verdicts, candidates.len());

    // 2. Size, modified time and extension; 3. the audio key.
    let open: Vec<usize> = (0..files.len())
        .filter(|&f| verdicts[f] == Verdict::New)
        .collect();
    for f in open {
        let file = files[f];
        let available = || (0..candidates.len()).filter(|&c| !taken[c]);
        let size = i64::try_from(file.size).ok();
        let ext = extension(&file.rel_path);
        let same_stat: Vec<usize> = available()
            .filter(|&c| {
                let c = &candidates[c];
                c.size.is_some()
                    && c.size == size
                    && c.mtime == Some(file.mtime_ms)
                    && extension(&c.rel_path) == ext
            })
            .collect();
        let pool = if same_stat.is_empty() {
            available().collect()
        } else {
            same_stat.clone()
        };
        let by_key =
            if same_stat.len() == 1 || !pool.iter().any(|&c| candidates[c].audio_key.is_some()) {
                Vec::new()
            } else {
                match key_of(file) {
                    Some(key) => pool
                        .iter()
                        .copied()
                        .filter(|&c| candidates[c].audio_key == Some(key))
                        .collect(),
                    None => Vec::new(),
                }
            };
        verdicts[f] = match (same_stat.len(), by_key.len()) {
            (1, _) => Verdict::Moved(same_stat[0]),
            (_, 1) => Verdict::Moved(by_key[0]),
            (_, n) if n > 1 => Verdict::Unresolved(by_key),
            (0, _) => Verdict::New,
            _ => Verdict::Unresolved(same_stat),
        };
    }
    // Two files that matched the same Song are both unresolved.
    settle(&mut verdicts, candidates.len());
    verdicts
}

/// Turns a candidate claimed by several files into an unresolved match for each of
/// them, and returns which candidates are now taken.
fn settle(verdicts: &mut [Verdict], candidates: usize) -> Vec<bool> {
    let mut claims = vec![0usize; candidates];
    for v in verdicts.iter() {
        if let Verdict::Moved(c) = v {
            claims[*c] += 1;
        }
    }
    let mut taken = vec![false; candidates];
    for v in verdicts.iter_mut() {
        if let Verdict::Moved(c) = *v {
            if claims[c] > 1 {
                *v = Verdict::Unresolved(vec![c]);
            } else {
                taken[c] = true;
            }
        }
    }
    taken
}

/// After the tag readers keyed `song_ids`: folds each brand-new Song whose audio key is
/// that of exactly one Missing Song into that Song, which keeps its id (so Playlists and
/// Plays stay attached) and takes the new Song's path, Tags and file IDs.
///
/// Only Songs nothing refers to yet are folded: not reviewed, in no Playlist, with no
/// Plays, Recording links or Separator overrides; and only into a Song that went
/// Missing before the new one was first seen. Returns how many were folded.
pub(super) fn relink_by_audio_key(
    tx: &Transaction<'_>,
    song_ids: &[Vec<u8>],
) -> rusqlite::Result<Vec<Vec<u8>>> {
    if song_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut fresh = tx.prepare_cached(
        "SELECT audio_key, first_seen_at, root_folder_id FROM song p
         WHERE id = ?1 AND status = 'present' AND reviewed_at IS NULL
           AND audio_key IS NOT NULL AND audio_key_version = ?2
           AND NOT EXISTS (SELECT 1 FROM playlist_entry WHERE song_id = p.id)
           AND NOT EXISTS (SELECT 1 FROM play WHERE song_id = p.id)
           AND NOT EXISTS (SELECT 1 FROM separator_override WHERE song_id = p.id)
           AND NOT EXISTS (SELECT 1 FROM recording_link
                           WHERE song_id = p.id OR other_song_id = p.id)
           AND NOT EXISTS (SELECT 1 FROM version_link
                           WHERE song_id = p.id OR other_song_id = p.id)",
    )?;
    let mut missing = tx.prepare_cached(
        "SELECT id FROM song
         WHERE status = 'missing' AND root_folder_id = ?3
           AND audio_key = ?1 AND audio_key_version = ?2 AND last_seen_at <= ?4
         LIMIT 2",
    )?;
    let mut folded = Vec::new();
    for new in song_ids {
        let row: Option<(Vec<u8>, i64, i64)> = fresh
            .query_row(params![new, AUDIO_KEY_VERSION], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })?;
        let Some((key, first_seen, root)) = row else {
            continue;
        };
        let found: Vec<Vec<u8>> = missing
            .query_map(params![key, AUDIO_KEY_VERSION, root, first_seen], |r| {
                r.get(0)
            })?
            .collect::<Result<_, _>>()?;
        let [old] = found.as_slice() else {
            continue;
        };
        fold(tx, new, old)?;
        folded.push(old.clone());
    }
    Ok(folded)
}

/// Moves Song `new`'s file, Tags and file IDs onto Song `old` and deletes `new` (and
/// whatever was derived from it).
fn fold(tx: &Transaction<'_>, new: &[u8], old: &[u8]) -> rusqlite::Result<()> {
    const COLUMNS: &str = "rel_path, status, size, mtime, audio_key, audio_key_version,
        is_cloud_only, tags_state, last_seen_at, codec, sample_rate, bit_depth, channels,
        duration_ms, id3_version, loudness_lufs, true_peak, title, album, album_artist,
        year, track_no, disc_no, is_compilation, isrc, unimportable_cause, unimportable_detail";
    tx.execute(
        &format!(
            "UPDATE song SET ({COLUMNS}) = (SELECT {COLUMNS} FROM song WHERE id = ?1) WHERE id = ?2"
        ),
        params![new, old],
    )?;
    tx.execute("DELETE FROM tag WHERE song_id = ?1", [old])?;
    tx.execute("UPDATE tag SET song_id = ?2 WHERE song_id = ?1", [new, old])?;
    tx.execute(
        "DELETE FROM song_file_id WHERE song_id = ?2
           AND device_id IN (SELECT device_id FROM song_file_id WHERE song_id = ?1)",
        [new, old],
    )?;
    tx.execute(
        "UPDATE song_file_id SET song_id = ?2 WHERE song_id = ?1",
        [new, old],
    )?;
    // Through Facets, so nothing derived is left pointing at the deleted Song.
    crate::facets::delete_songs(tx, &[new.to_vec()])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(rel_path: &str, size: u64, mtime_ms: i64, file_id: Option<u64>) -> FoundFile {
        FoundFile {
            rel_path: rel_path.into(),
            kind: super::super::FileKind::Audio,
            size,
            mtime_ms,
            file_id: file_id.map(super::super::FileId::from_u64),
            cloud_only: false,
        }
    }

    fn song(
        rel_path: &str,
        size: i64,
        mtime: i64,
        file_id: Option<u64>,
        key: Option<u8>,
    ) -> Candidate {
        Candidate {
            id: rel_path.as_bytes().to_vec(),
            rel_path: rel_path.into(),
            size: Some(size),
            mtime: Some(mtime),
            audio_key: key.map(|k| AudioKey::from_bytes([k; 16])),
            file_id: file_id.map(|id| id.to_be_bytes().to_vec()),
        }
    }

    fn run(
        files: &[FoundFile],
        songs: &[Candidate],
        keys: &[(&str, u8)],
    ) -> (Vec<Verdict>, Vec<String>) {
        let files: Vec<&FoundFile> = files.iter().collect();
        let mut keyed = Vec::new();
        let verdicts = match_files(&files, songs, &mut |f| {
            keyed.push(f.rel_path.clone());
            keys.iter()
                .find(|(p, _)| *p == f.rel_path)
                .map(|&(_, k)| AudioKey::from_bytes([k; 16]))
        });
        (verdicts, keyed)
    }

    #[test]
    fn the_file_id_decides_first() {
        let songs = [
            song("old.mp3", 10, 1, Some(7), None),
            song("other.mp3", 10, 1, None, None),
        ];
        let (v, keyed) = run(&[file("new.mp3", 10, 1, Some(7))], &songs, &[]);
        assert_eq!(v, [Verdict::Moved(0)]);
        assert!(keyed.is_empty());
    }

    #[test]
    fn size_mtime_and_extension_must_all_agree() {
        let songs = [
            song("a.mp3", 10, 1, None, None),
            song("b.flac", 10, 1, None, None),
            song("c.mp3", 11, 1, None, None),
        ];
        let (v, _) = run(&[file("x/A.MP3", 10, 1, None)], &songs, &[]);
        assert_eq!(v, [Verdict::Moved(0)]);
        let (v, _) = run(&[file("x/a.ogg", 10, 1, None)], &songs, &[]);
        assert_eq!(v, [Verdict::New]);
    }

    #[test]
    fn several_candidates_are_unresolved_unless_the_audio_key_decides() {
        let songs = [
            song("a.mp3", 10, 1, None, Some(1)),
            song("b.mp3", 10, 1, None, Some(2)),
        ];
        let (v, _) = run(&[file("new.mp3", 10, 1, None)], &songs, &[("new.mp3", 2)]);
        assert_eq!(v, [Verdict::Moved(1)]);
        let (v, _) = run(&[file("new.mp3", 10, 1, None)], &songs, &[]);
        assert_eq!(v, [Verdict::Unresolved(vec![0, 1])]);
    }

    #[test]
    fn the_audio_key_matches_when_nothing_else_does() {
        let songs = [
            song("a.mp3", 10, 1, None, Some(1)),
            song("b.mp3", 20, 2, None, Some(2)),
        ];
        let (v, _) = run(&[file("new.mp3", 99, 9, None)], &songs, &[("new.mp3", 1)]);
        assert_eq!(v, [Verdict::Moved(0)]);
        let (v, _) = run(&[file("new.mp3", 99, 9, None)], &songs, &[("new.mp3", 3)]);
        assert_eq!(v, [Verdict::New]);
    }

    #[test]
    fn files_are_not_read_when_no_candidate_has_a_key() {
        let songs = [song("a.mp3", 10, 1, None, None)];
        let (v, keyed) = run(&[file("new.mp3", 99, 9, None)], &songs, &[]);
        assert_eq!(v, [Verdict::New]);
        assert!(keyed.is_empty());
    }

    #[test]
    fn two_files_claiming_one_song_are_both_unresolved() {
        let songs = [song("a.mp3", 10, 1, None, None)];
        let (v, _) = run(
            &[
                file("copy 1.mp3", 10, 1, None),
                file("copy 2.mp3", 10, 1, None),
            ],
            &songs,
            &[],
        );
        assert_eq!(
            v,
            [Verdict::Unresolved(vec![0]), Verdict::Unresolved(vec![0])]
        );
    }

    #[test]
    fn songs_matched_by_file_id_are_not_matched_again() {
        let songs = [song("a.mp3", 10, 1, Some(7), None)];
        let (v, _) = run(
            &[
                file("moved.mp3", 10, 1, Some(7)),
                file("copy.mp3", 10, 1, Some(8)),
            ],
            &songs,
            &[],
        );
        assert_eq!(v, [Verdict::Moved(0), Verdict::New]);
    }
}
