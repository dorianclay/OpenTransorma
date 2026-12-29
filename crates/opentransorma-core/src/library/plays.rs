//! Listening History: recording Plays and folding them in from the event files
//! (docs/spec/library-database.md, "Where it lives" and the `play` table).
//!
//! Each device appends its Plays to its own files,
//! `<Root Folder>/.opentransorma/events/<device-id>/<yyyy-mm>.jsonl` (the month of the
//! Play's start, in UTC), one JSON object per line with a `v` field. Only this device
//! ever writes its own files, so they never conflict. A Play goes to the event file
//! first, then into the `play` table; the table is the folded view of every device's
//! files.
//!
//! **Folding** reads every device's files and inserts the Plays the `play` table doesn't
//! have yet (by id). How far each file has been read is kept in `play_event_file`, so
//! each fold only reads what was appended since. A trailing line without its newline
//! (still being written, or half-synced) is left for the next fold. The Library folds
//! on open and again when the user resolves a Divergence, so Plays from the side that
//! wasn't kept are never lost.
//!
//! **Root Folder unavailable:** if the event file can't be written (offline, read-only
//! folder), the Play waits in `pending-plays.jsonl` in this Library's app-data folder
//! and is still inserted into the `play` table. The next Play, open or fold moves the
//! waiting lines into the event file. Folding the same Play twice is harmless.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{LIBRARY_FOLDER, Library, LibraryError};
use crate::app_data::AppData;
use crate::lastfm;
use crate::plays::HeardPlay;
use crate::queue::SongId;

/// The folder inside `.opentransorma/` that holds each device's Play event files.
pub const EVENTS_FOLDER: &str = "events";

/// The `v` this app writes in each event line. Lines with a newer `v` are left for a
/// newer app.
pub const PLAY_EVENT_VERSION: u32 = 1;

/// Plays that couldn't be written to the Root Folder yet, in this Library's app-data.
const PENDING_FILE: &str = "pending-plays.jsonl";

/// One Play in Listening History, as stored in the `play` table and the event files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Play {
    /// UUID v7.
    pub id: Uuid,
    /// `None` once the Song is removed from the Library (or if this copy of the Library
    /// never had it).
    pub song_id: Option<SongId>,
    /// Unix milliseconds, UTC.
    pub started_at: i64,
    /// The device's time zone when it started, in minutes from UTC.
    pub tz_offset_min: i32,
    /// How long the user actually listened.
    pub played_ms: u64,
    pub duration_ms: u64,
    pub device_id: Uuid,
    /// The Song's names as they were at play time, so scrobbling works after tag edits.
    /// Several Artist tag values are joined with `", "`, the usual way artists are written.
    pub artist: Option<String>,
    /// The Artists one by one, in order, as the Library split them at play time
    /// (Separators and Split Exceptions). Empty when the Song had none, and for Plays
    /// recorded before this was added. Optional in the event files, so it needs no new
    /// [`PLAY_EVENT_VERSION`]: older apps skip it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artists: Vec<String>,
    pub title: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
}

/// One line of an event file.
#[derive(Serialize, Deserialize)]
struct PlayEvent {
    v: u32,
    #[serde(flatten)]
    play: Play,
}

#[derive(Deserialize)]
struct EventVersion {
    v: u32,
}

/// Derived from Listening History, never stored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayStats {
    pub play_count: u64,
    /// Unix milliseconds, UTC.
    pub last_played_at: Option<i64>,
}

/// What a Play copies from the Song.
struct SongNames {
    id: SongId,
    duration_ms: Option<u64>,
    artist: Option<String>,
    artists: Vec<String>,
    title: Option<String>,
    album: Option<String>,
    album_artist: Option<String>,
}

impl Library {
    /// Records a listening that counts as a Play (from
    /// [`PlayTracker`](crate::plays::PlayTracker)): appends it to this device's event
    /// file, then inserts it into Listening History. The Song is found by its path and
    /// its names are copied now.
    ///
    /// Returns `None` if the path isn't a Song of this Library. In a read-only Library
    /// the Play is only appended to the event file (which is this device's alone); it
    /// joins Listening History when the Library is next opened for changes here or
    /// on the device holding the lease.
    pub fn record_play(
        &self,
        app: &AppData,
        heard: &HeardPlay,
    ) -> Result<Option<Play>, LibraryError> {
        self.record_play_to(app, heard, None)
    }

    /// [`Library::record_play`], and keeps the Play among those waiting to be sent to
    /// Last.fm when it has a destination ([`lastfm::destination`]), in a read-only
    /// Library too. It is kept before it is recorded: once a Play is in Listening
    /// History, a crash can't lose it for Last.fm.
    pub fn record_play_to(
        &self,
        app: &AppData,
        heard: &HeardPlay,
        lastfm: Option<lastfm::Destination>,
    ) -> Result<Option<Play>, LibraryError> {
        let Some(song) = self.song_at(&heard.path)? else {
            log::warn!("not recording a Play: not a Song of this Library");
            log::debug!("not recording a Play of {}", heard.path.display());
            return Ok(None);
        };
        let play = Play {
            id: Uuid::now_v7(),
            song_id: Some(song.id),
            started_at: heard.started_at,
            tz_offset_min: heard.tz_offset_min,
            played_ms: heard.played_ms,
            duration_ms: heard.duration_ms.or(song.duration_ms).unwrap_or(0),
            device_id: app.device()?.device_id,
            artist: song.artist,
            artists: song.artists,
            title: song.title,
            album: song.album,
            album_artist: song.album_artist,
        };
        if let Some(to) = lastfm {
            lastfm::keep(app, to, &play);
        }
        self.log_play(&play);
        if !self.is_read_only() {
            insert_play(&self.conn, &play)?;
        }
        Ok(Some(play))
    }

    /// What Last.fm is told about the Song at `path` while it plays: the same names a Play
    /// of it would be sent with. `None` if it isn't a Song of this Library, or has no
    /// Title or no Artist.
    pub fn lastfm_track(&self, path: &Path) -> Result<Option<lastfm::Track>, LibraryError> {
        Ok(self.song_at(path)?.and_then(|song| {
            lastfm::Track::new(
                &song.artists,
                song.title.as_deref(),
                song.album.as_deref(),
                song.album_artist.as_deref(),
                song.duration_ms.unwrap_or(0),
            )
        }))
    }

    /// Folds every device's event files into Listening History: inserts the Plays it
    /// doesn't have yet. Returns how many were inserted. Does nothing in a read-only
    /// Library.
    pub fn fold_plays(&self) -> Result<usize, LibraryError> {
        if self.is_read_only() {
            return Ok(0);
        }
        self.flush_pending_plays();
        let events = self.root_folder.join(LIBRARY_FOLDER).join(EVENTS_FOLDER);
        let files = match event_files(&events) {
            Ok(files) => files,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(source) => {
                return Err(LibraryError::Io {
                    path: events,
                    source,
                });
            }
        };

        // Read what is new first, so a fold with nothing new writes nothing.
        let mut new = Vec::new();
        for (key, path) in files {
            let folded: Option<i64> = self
                .conn
                .query_row(
                    "SELECT folded_bytes FROM play_event_file WHERE file = ?1",
                    [&key],
                    |r| r.get(0),
                )
                .optional()?;
            let folded = folded.unwrap_or(0) as u64;
            match read_after(&path, folded) {
                Ok(Some((start, bytes))) => new.push((key, folded, start, bytes)),
                Ok(None) => {}
                Err(e) => log::warn!("couldn't read Plays from {key}: {e}"),
            }
        }
        if new.is_empty() {
            return Ok(0);
        }

        let tx = self.conn.unchecked_transaction()?;
        let mut inserted = 0;
        for (key, folded, start, bytes) in new {
            let (consumed, n) = fold_lines(&tx, &key, &bytes)?;
            inserted += n;
            let offset = start + consumed;
            if offset != folded {
                tx.execute(
                    "INSERT INTO play_event_file (file, folded_bytes) VALUES (?1, ?2)
                     ON CONFLICT (file) DO UPDATE SET folded_bytes = excluded.folded_bytes",
                    (&key, offset as i64),
                )?;
            }
        }
        tx.commit()?;
        Ok(inserted)
    }

    /// How often a Song has been played, and when last.
    pub fn play_stats(&self, song: SongId) -> Result<PlayStats, LibraryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT play_count, last_played_at FROM song_play_stats WHERE song_id = ?1",
                [song.0.as_bytes()],
                |r| {
                    Ok(PlayStats {
                        play_count: r.get::<_, i64>(0)? as u64,
                        last_played_at: r.get(1)?,
                    })
                },
            )
            .optional()?
            .unwrap_or_default())
    }

    /// Listening History, most recent first.
    pub fn listening_history(&self, limit: usize) -> Result<Vec<Play>, LibraryError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, song_id, started_at, tz_offset_min, played_ms, duration_ms,
                    device_id, artist, title, album, album_artist, artists
             FROM play ORDER BY started_at DESC, id DESC LIMIT ?1",
        )?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let plays = stmt
            .query_map([limit], play_from_row)?
            .collect::<Result<_, _>>()?;
        Ok(plays)
    }

    /// Folds Plays as part of opening or resolving a Divergence. A failure is logged,
    /// not raised: the event files are still there for the next fold.
    pub(crate) fn fold_plays_logged(&self) {
        if let Err(e) = self.fold_plays() {
            log::warn!("couldn't fold Plays into the Library: {e}");
        }
    }

    /// Appends a Play to this device's event file, or to the pending file in app-data if
    /// the Root Folder can't be written.
    fn log_play(&self, play: &Play) {
        self.flush_pending_plays();
        let line = event_line(play);
        let path = self.event_file(play);
        if let Err(e) = append_line(&path, &line) {
            log::warn!(
                "couldn't write a Play to its event file: {e}; keeping it in app-data until \
                 the Root Folder can be written"
            );
            let pending = self.dir.join(PENDING_FILE);
            if let Err(e) = append_line(&pending, &line) {
                log::error!(
                    "couldn't keep a Play in {}: {e}",
                    pending.file_name().unwrap_or_default().display()
                );
            }
        }
    }

    /// Moves Plays waiting in app-data into their event files, if the Root Folder can be
    /// written now.
    fn flush_pending_plays(&self) {
        let pending = self.dir.join(PENDING_FILE);
        let bytes = match std::fs::read(&pending) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return,
            Err(e) => {
                log::warn!(
                    "couldn't read {}: {e}",
                    pending.file_name().unwrap_or_default().display()
                );
                return;
            }
        };
        for line in bytes.split(|&b| b == b'\n') {
            let line = line.trim_ascii();
            if line.is_empty() {
                continue;
            }
            let Ok(event) = serde_json::from_slice::<PlayEvent>(line) else {
                log::warn!(
                    "dropping a damaged line from {}",
                    pending.file_name().unwrap_or_default().display()
                );
                continue;
            };
            // On failure the whole file stays; lines already moved are folded once.
            if append_line(&self.event_file(&event.play), line).is_err() {
                return;
            }
        }
        if let Err(e) = std::fs::remove_file(&pending) {
            log::warn!(
                "couldn't remove {}: {e}",
                pending.file_name().unwrap_or_default().display()
            );
        }
    }

    fn event_file(&self, play: &Play) -> PathBuf {
        let month = chrono::DateTime::from_timestamp_millis(play.started_at)
            .unwrap_or_default()
            .format("%Y-%m");
        self.root_folder
            .join(LIBRARY_FOLDER)
            .join(EVENTS_FOLDER)
            .join(play.device_id.to_string())
            .join(format!("{month}.jsonl"))
    }

    /// The Song whose file is at `path`, with what a Play copies from it.
    fn song_at(&self, path: &Path) -> Result<Option<SongNames>, LibraryError> {
        let Some(rel_path) = rel_path(&self.root_folder, path) else {
            return Ok(None);
        };
        let Some(mut song) = self
            .conn
            .query_row(
                "SELECT id, duration_ms,
                        (SELECT group_concat(value, ', ' ORDER BY ord) FROM tag
                         WHERE tag.song_id = song.id AND field = 'ARTIST'),
                        title, album, album_artist
                 FROM song WHERE rel_path = ?1
                 ORDER BY status = 'present' DESC LIMIT 1",
                [rel_path],
                |r| {
                    Ok(SongNames {
                        id: SongId(uuid_from(r, 0)?),
                        duration_ms: r.get::<_, Option<i64>>(1)?.map(|d| d.max(0) as u64),
                        artist: r.get(2)?,
                        artists: Vec::new(),
                        title: r.get(3)?,
                        album: r.get(4)?,
                        album_artist: r.get(5)?,
                    })
                },
            )
            .optional()?
        else {
            return Ok(None);
        };
        // The Library's own splitting, never the joined text split again.
        song.artists = self
            .conn
            .prepare_cached(
                "SELECT value FROM song_facet WHERE song_id = ?1 AND facet = 'artist'
                 ORDER BY ord",
            )?
            .query_map([song.id.0.as_bytes()], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(Some(song))
    }
}

/// Inserts a Play unless the table has it already. Returns whether it was new.
fn insert_play(conn: &Connection, play: &Play) -> rusqlite::Result<bool> {
    let song_id = play.song_id.map(|s| *s.0.as_bytes());
    let artists = (!play.artists.is_empty())
        .then(|| serde_json::to_string(&play.artists).expect("names always serialise"));
    let inserted = conn.execute(
        // A Song this copy of the Library doesn't have (yet) leaves song_id empty; the
        // names still say what was played.
        "INSERT OR IGNORE INTO play (id, song_id, started_at, tz_offset_min, played_ms,
                                     duration_ms, device_id, artist, title, album,
                                     album_artist, artists)
         VALUES (?1, (SELECT id FROM song WHERE id = ?2), ?3, ?4, ?5, ?6, ?7, ?8, ?9,
                 ?10, ?11, ?12)",
        (
            play.id.as_bytes(),
            song_id,
            play.started_at,
            play.tz_offset_min,
            play.played_ms as i64,
            play.duration_ms as i64,
            play.device_id.as_bytes(),
            &play.artist,
            &play.title,
            &play.album,
            &play.album_artist,
            artists,
        ),
    )?;
    Ok(inserted > 0)
}

fn play_from_row(r: &Row<'_>) -> rusqlite::Result<Play> {
    let song_id: Option<Vec<u8>> = r.get(1)?;
    let artists: Option<String> = r.get(11)?;
    Ok(Play {
        id: uuid_from(r, 0)?,
        song_id: song_id.and_then(|b| Uuid::from_slice(&b).ok()).map(SongId),
        started_at: r.get(2)?,
        tz_offset_min: r.get(3)?,
        played_ms: r.get::<_, i64>(4)?.max(0) as u64,
        duration_ms: r.get::<_, i64>(5)?.max(0) as u64,
        device_id: uuid_from(r, 6)?,
        artist: r.get(7)?,
        artists: artists
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default(),
        title: r.get(8)?,
        album: r.get(9)?,
        album_artist: r.get(10)?,
    })
}

fn uuid_from(r: &Row<'_>, i: usize) -> rusqlite::Result<Uuid> {
    let bytes: Vec<u8> = r.get(i)?;
    Uuid::from_slice(&bytes).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Blob, Box::new(e))
    })
}

fn event_line(play: &Play) -> Vec<u8> {
    serde_json::to_vec(&PlayEvent {
        v: PLAY_EVENT_VERSION,
        play: play.clone(),
    })
    .expect("Plays always serialise")
}

/// Appends one line and makes it durable. A previous line left without its newline (an
/// interrupted write) is ended first, so the new line is never glued onto it.
fn append_line(path: &Path, line: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Opened for writing, not appending: Windows needs write access to flush. This
    // device is the only writer of its files.
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    let len = file.seek(SeekFrom::End(0))?;
    let mut buf = Vec::with_capacity(line.len() + 2);
    if len > 0 {
        let mut last = [0u8];
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        if last[0] != b'\n' {
            buf.push(b'\n');
        }
        file.seek(SeekFrom::End(0))?;
    }
    buf.extend_from_slice(line);
    buf.push(b'\n');
    file.write_all(&buf)?;
    file.sync_data()
}

/// Every `*.jsonl` file under `events/<device-id>/`, keyed `<device-id>/<name>`, in a
/// stable order. Conflicted copies a sync client made are folded too.
fn event_files(events: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    for device in std::fs::read_dir(events)? {
        let device = device?;
        if !device.file_type()?.is_dir() {
            continue;
        }
        let Some(device_name) = device.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        for file in std::fs::read_dir(device.path())? {
            let file = file?;
            let name = file.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.ends_with(".jsonl") && file.file_type()?.is_file() {
                files.push((format!("{device_name}/{name}"), file.path()));
            }
        }
    }
    files.sort();
    Ok(files)
}

/// The bytes of `path` after `folded`, with the offset they start at; `None` if nothing
/// was added. A file shorter than `folded` was replaced: it is read again from the start.
fn read_after(path: &Path, folded: u64) -> io::Result<Option<(u64, Vec<u8>)>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    if len == folded {
        return Ok(None);
    }
    let start = if len < folded { 0 } else { folded };
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Some((start, bytes)))
}

/// Inserts the Plays in the complete lines of `bytes`. Returns how many bytes were
/// folded (up to the end of the last complete line, or up to a line from a newer app)
/// and how many Plays were new.
fn fold_lines(conn: &Connection, file: &str, bytes: &[u8]) -> rusqlite::Result<(u64, usize)> {
    let mut consumed = 0;
    let mut inserted = 0;
    // Only lines ending in a newline: the rest may still be being written.
    let complete = bytes
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(&[][..], |end| &bytes[..=end]);
    for raw in complete.split_inclusive(|&b| b == b'\n') {
        let line = raw.trim_ascii();
        if !line.is_empty() {
            match serde_json::from_slice::<EventVersion>(line) {
                // Left for a newer app: folding stops here so it is read again later.
                Ok(EventVersion { v }) if v > PLAY_EVENT_VERSION => break,
                Ok(_) => match serde_json::from_slice::<PlayEvent>(line) {
                    Ok(event) => inserted += usize::from(insert_play(conn, &event.play)?),
                    Err(e) => log::warn!("skipping a damaged Play in {file}: {e}"),
                },
                Err(e) => log::warn!("skipping a damaged Play in {file}: {e}"),
            }
        }
        consumed += raw.len() as u64;
    }
    Ok((consumed, inserted))
}

/// `path` relative to the Root Folder, `/`-separated as stored in `song.rel_path`.
fn rel_path(root: &Path, path: &Path) -> Option<String> {
    let rel = match path.strip_prefix(root) {
        Ok(rel) => rel.to_owned(),
        Err(_) => path
            .canonicalize()
            .ok()?
            .strip_prefix(root)
            .ok()?
            .to_owned(),
    };
    let parts = rel
        .components()
        .map(|c| match c {
            Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

#[cfg(test)]
mod tests;
