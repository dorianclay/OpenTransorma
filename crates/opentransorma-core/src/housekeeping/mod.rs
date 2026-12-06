//! The Housekeeping Crate: everything in a Library that needs the user's attention
//! (GLOSSARY.md: Housekeeping Crate; docs/spec/housekeeping-crate.md).
//!
//! **Items** come in kinds ([`ItemKind`]), grouped into [`Section`]s, most urgent first.
//! Almost all are **computed on demand** from the Library Database, so a fixed item
//! leaves the Crate as soon as its data changes. What can't be recomputed is stored:
//! `write_failure` (tag writes the guard refused), `crate_note` (Songs added by hand), `unresolved_match` (written by the
//! scan), `playlist_import.changed_at` (written by playlist import), `song.reviewed_at`
//! and the first scan's time (`library_setting` `crate.first_scan_at`, for New).
//!
//! **Dismissals** (`crate_dismissal`) hold the item's kind, its subject (a Song id, a
//! path, a value key…) and a fingerprint of the data the item was based on. A dismissed
//! item is hidden while its fingerprint still matches, and comes back as soon as that
//! data changes (for Song items, any of the Song's Tags).
//!
//! **Queries:** [`overview`] counts every kind (the Crate tab's badge and each section's
//! count); [`items`] returns one kind's items a page at a time, with the Songs they
//! name. **Actions** are in `actions.rs`; every one refuses a read-only Library.

mod actions;
mod items;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::facets::Facet;
use crate::library::songs::{self, SongRow};
use crate::library::{Library, LibraryError};
use crate::now_playing::AlbumRef;
use crate::playlists::PlaylistId;
use crate::queue::SongId;
use crate::recordings::RecordingError;
use crate::scan::ScanError;
use crate::tags::UnimportableCause;
use crate::versions::VersionError;
use items::{Found, collect};

pub use actions::{
    PlaylistReimport, SplitScope, accept_link, accept_version, add_by_hand, clear_write_failures,
    dismiss, done_by_hand, find_unmatched_entry, gap_checklist, keep_my_playlist,
    mark_all_reviewed, mark_reviewed, never_split, pick_match, record_write_failure,
    reimport_playlist, reject_link, reject_version, relink, remove_missing, remove_unmatched_entry,
    set_gap_checklist, set_note, split_on, swap_in, undismiss, undo_link, undo_version,
    variant_songs,
};
pub(crate) use items::{
    GapFacts, gaps_in, parse_variant_subject, title_is_only_the_file_name, variant_key,
};

/// The `library_setting` key holding when the Library's first scan ran (Unix ms).
pub const FIRST_SCAN_SETTING: &str = "crate.first_scan_at";

/// The `library_setting` key holding the tag-gap checklist (a JSON array of fields).
pub const CHECKLIST_SETTING: &str = "crate.gap_checklist";

/// The checklist a Library starts with. `TITLE` counts as a gap when the Title is only
/// the file name; `YEAR` is the Song's year from `DATE` or `YEAR`; `COVER` is embedded
/// cover art, which the tag cache doesn't record yet, so it finds nothing for now.
pub const DEFAULT_CHECKLIST: &[&str] =
    &["TITLE", "ARTIST", "ALBUMARTIST", "GENRE", "YEAR", "COVER"];

/// Joiners that suggest a multi-value field holds several values its Separators didn't
/// split. Compared ignoring ASCII case.
pub const JOINERS: &[&str] = &[" feat. ", " ft. ", " x ", " / ", "; ", " & "];

#[derive(Debug, thiserror::Error)]
pub enum CrateError {
    #[error("that item is no longer in the housekeeping crate")]
    NoItem,
    #[error("Song {0} is not in this library")]
    UnknownSong(Uuid),
    #[error("that song isn't missing")]
    NotMissing,
    #[error("{0} is not in the root folder")]
    NotInRootFolder(String),
    #[error("{0} is not an audio file the library can hold")]
    NotAudio(String),
    #[error("{0} is the song's own file")]
    SameSong(String),
    #[error("that song is not another copy of the same recording")]
    NotSameRecording,
    #[error("that song is not one of the file's possible matches")]
    NotACandidate,
    #[error("{0:?} can't be a checklist field")]
    BadField(String),
    #[error("{path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error(transparent)]
    Library(#[from] LibraryError),
    #[error(transparent)]
    Recording(#[from] RecordingError),
    #[error(transparent)]
    Version(#[from] VersionError),
    #[error(transparent)]
    Scan(#[from] ScanError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

/// A section of the Crate, most urgent first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    Problems,
    NeedsDecision,
    New,
    TagGaps,
    NotReadYet,
}

impl Section {
    /// Whether the Crate tab's badge counts this section's items.
    pub fn in_badge(self) -> bool {
        matches!(self, Section::Problems | Section::NeedsDecision)
    }

    pub const ALL: [Section; 5] = [
        Section::Problems,
        Section::NeedsDecision,
        Section::New,
        Section::TagGaps,
        Section::NotReadYet,
    ];
}

/// What an item is about. The order of [`ItemKind::ALL`] is the order on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    /// A tag write the guard refused (`write_failure`).
    WriteFailure,
    /// A file that can't be decoded (DRM, unsupported, corrupt).
    Unimportable,
    /// A Song whose file can't be found.
    Missing,
    /// A file that matches several Songs (`unresolved_match`).
    UnresolvedMatch,
    /// Two Songs that look like the same Recording.
    RecordingSuggestion,
    /// A Song that looks like a version (remix, edit, live…) of another Recording.
    VersionSuggestion,
    /// An imported playlist file that changed on disk.
    PlaylistChanged,
    /// An entry of an imported playlist file that matched no Song
    /// (`playlist_import_unresolved`), shown under its Playlist.
    UnmatchedEntry,
    /// A Song the user added to the Crate by hand, with an optional note (`crate_note`).
    ByHand,
    /// A Song first seen after the first scan, not reviewed yet.
    New,
    /// Fields on the Library's checklist that a Song leaves empty.
    TagGap,
    /// A Song with no Album.
    LooseTrack,
    /// Spellings of one Artist, Album, Genre or Style that differ only in case, accents,
    /// whitespace or `&`/`and`.
    SpellingVariant,
    /// A multi-value field holding a likely joiner that isn't its Separator.
    SuspiciousSeparator,
    /// A cloud-only file no device has read.
    NotReadYet,
}

impl ItemKind {
    pub const ALL: [ItemKind; 15] = [
        ItemKind::WriteFailure,
        ItemKind::Unimportable,
        ItemKind::Missing,
        ItemKind::UnresolvedMatch,
        ItemKind::RecordingSuggestion,
        ItemKind::VersionSuggestion,
        ItemKind::PlaylistChanged,
        ItemKind::UnmatchedEntry,
        ItemKind::ByHand,
        ItemKind::New,
        ItemKind::TagGap,
        ItemKind::LooseTrack,
        ItemKind::SpellingVariant,
        ItemKind::SuspiciousSeparator,
        ItemKind::NotReadYet,
    ];

    /// As stored in `crate_dismissal.kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            ItemKind::WriteFailure => "write_failure",
            ItemKind::Unimportable => "unimportable",
            ItemKind::Missing => "missing",
            ItemKind::UnresolvedMatch => "unresolved_match",
            ItemKind::RecordingSuggestion => "recording_suggestion",
            ItemKind::VersionSuggestion => "version_suggestion",
            ItemKind::PlaylistChanged => "playlist_changed",
            ItemKind::UnmatchedEntry => "unmatched_entry",
            ItemKind::ByHand => "by_hand",
            ItemKind::New => "new",
            ItemKind::TagGap => "tag_gap",
            ItemKind::LooseTrack => "loose_track",
            ItemKind::SpellingVariant => "spelling_variant",
            ItemKind::SuspiciousSeparator => "suspicious_separator",
            ItemKind::NotReadYet => "not_read_yet",
        }
    }

    pub fn section(self) -> Section {
        match self {
            ItemKind::WriteFailure | ItemKind::Unimportable => Section::Problems,
            ItemKind::Missing
            | ItemKind::UnresolvedMatch
            | ItemKind::RecordingSuggestion
            | ItemKind::VersionSuggestion
            | ItemKind::PlaylistChanged
            | ItemKind::UnmatchedEntry
            | ItemKind::ByHand => Section::NeedsDecision,
            ItemKind::New => Section::New,
            ItemKind::TagGap
            | ItemKind::LooseTrack
            | ItemKind::SpellingVariant
            | ItemKind::SuspiciousSeparator => Section::TagGaps,
            ItemKind::NotReadYet => Section::NotReadYet,
        }
    }
}

/// Which field a spelling variant is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VariantField {
    Artist,
    AlbumArtist,
    Album,
    Genre,
    Style,
}

impl VariantField {
    pub fn as_str(self) -> &'static str {
        match self {
            VariantField::Artist => "artist",
            VariantField::AlbumArtist => "album_artist",
            VariantField::Album => "album",
            VariantField::Genre => "genre",
            VariantField::Style => "style",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [
            VariantField::Artist,
            VariantField::AlbumArtist,
            VariantField::Album,
            VariantField::Genre,
            VariantField::Style,
        ]
        .into_iter()
        .find(|f| f.as_str() == s)
    }
}

/// One spelling of a value and how many Songs use it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Spelling {
    pub value: String,
    pub songs: usize,
}

/// What an item says, by kind. Songs are named by id; [`ItemPage::songs`] has them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Detail {
    WriteFailure {
        id: i64,
        song: SongId,
        attempted_at: i64,
        fields: Vec<String>,
        reason: String,
    },
    /// New, Loose track and Not read yet items: just the Song.
    Song { song: SongId },
    /// A file that can't be imported, and why. Both are `None` for a Song found
    /// Unimportable before the reason was kept, until its file is read again.
    Unimportable {
        song: SongId,
        /// What the Crate explains in plain words.
        cause: Option<UnimportableCause>,
        /// The reader's technical message.
        detail: Option<String>,
    },
    Missing {
        song: SongId,
        last_seen_at: i64,
        /// How many Playlists hold it.
        playlists: usize,
        /// Other copies of its Recording that aren't Missing, to swap in.
        copies: Vec<SongId>,
    },
    UnresolvedMatch {
        /// The file, root-relative.
        rel_path: String,
        size: i64,
        mtime: i64,
        candidates: Vec<SongId>,
    },
    RecordingSuggestion {
        song: SongId,
        other: SongId,
        /// The Albums the two Songs are on (`None`: on no Album), so the user can tell
        /// the copies apart where they decide.
        song_album: Option<AlbumRef>,
        other_album: Option<AlbumRef>,
    },
    VersionSuggestion {
        /// The Song whose Title has a version label.
        version: SongId,
        /// The Song whose Title is that Title without it.
        original: SongId,
        /// The version's label, as its Title spells it ("Extended Mix").
        label: String,
        version_album: Option<AlbumRef>,
        original_album: Option<AlbumRef>,
    },
    PlaylistChanged {
        /// The playlist file, root-relative.
        rel_path: String,
        playlist: PlaylistId,
        playlist_name: String,
        changed_at: i64,
    },
    UnmatchedEntry {
        /// The playlist file, root-relative.
        rel_path: String,
        playlist: PlaylistId,
        playlist_name: String,
        /// Its position among the file's entries, counted from 0.
        ord: usize,
        /// The entry as written in the file.
        entry: String,
    },
    ByHand {
        song: SongId,
        /// What the user means to address; empty for none.
        note: String,
        added_at: i64,
    },
    TagGap {
        song: SongId,
        /// The checklist fields it leaves empty.
        fields: Vec<String>,
    },
    SpellingVariant {
        field: VariantField,
        /// Most-used first.
        spellings: Vec<Spelling>,
    },
    SuspiciousSeparator {
        song: SongId,
        facet: Facet,
        /// The Tag field that feeds the Facet.
        field: String,
        value: String,
        /// The joiners found, as spelled in the value.
        joiners: Vec<String>,
    },
}

impl Detail {
    /// The Songs this item names.
    pub fn songs(&self) -> Vec<SongId> {
        match self {
            Detail::WriteFailure { song, .. }
            | Detail::Song { song }
            | Detail::Unimportable { song, .. }
            | Detail::TagGap { song, .. }
            | Detail::ByHand { song, .. }
            | Detail::SuspiciousSeparator { song, .. } => vec![*song],
            Detail::Missing { song, copies, .. } => std::iter::once(*song)
                .chain(copies.iter().copied())
                .collect(),
            Detail::UnresolvedMatch { candidates, .. } => candidates.clone(),
            Detail::RecordingSuggestion { song, other, .. } => vec![*song, *other],
            Detail::VersionSuggestion {
                version, original, ..
            } => vec![*version, *original],
            Detail::PlaylistChanged { .. }
            | Detail::UnmatchedEntry { .. }
            | Detail::SpellingVariant { .. } => Vec::new(),
        }
    }
}

/// One item of the Crate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub kind: ItemKind,
    /// What the item is about, unique within its kind: what [`dismiss`] takes.
    pub subject: String,
    pub dismissed: bool,
    pub detail: Detail,
}

/// Active items, or the Dismissed filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    Active,
    Dismissed,
}

/// A page of one kind's items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemPage {
    pub kind: ItemKind,
    /// How many items there are in all (for this filter).
    pub total: usize,
    pub offset: usize,
    pub items: Vec<Item>,
    /// Every Song the page's items name.
    pub songs: Vec<SongRow>,
}

/// How many items one kind has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KindCount {
    pub kind: ItemKind,
    pub active: usize,
    pub dismissed: usize,
}

/// One section's count, and its kinds'.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionCount {
    pub section: Section,
    pub active: usize,
    pub dismissed: usize,
    pub kinds: Vec<KindCount>,
}

/// Every count the Crate shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    /// The Crate tab's badge: the active items that need the user (Problems and Needs
    /// a decision), unmatched playlist entries counting once per Playlist. New, Tag gaps and Not read yet are counted in their sections only,
    /// so a big Library's gentler housekeeping doesn't swamp it.
    pub badge: usize,
    /// Every dismissed item still in the Crate's data (the Dismissed filter).
    pub dismissed: usize,
    pub sections: Vec<SectionCount>,
    /// The total size of the Not read yet files, for "Download & read".
    pub not_read_yet_bytes: u64,
}

/// Counts every kind of item.
pub fn overview(library: &Library) -> Result<Overview, CrateError> {
    let conn = library.conn();
    let dismissals = Dismissals::load(conn)?;
    let mut sections: Vec<SectionCount> = Section::ALL
        .iter()
        .map(|&section| SectionCount {
            section,
            active: 0,
            dismissed: 0,
            kinds: Vec::new(),
        })
        .collect();
    let mut badge = 0;
    for kind in ItemKind::ALL {
        let found = collect(library, kind)?;
        let mut count = KindCount {
            kind,
            active: 0,
            dismissed: 0,
        };
        // Unmatched playlist entries count once per Playlist in the badge.
        let mut playlists = HashSet::new();
        for f in &found {
            if dismissals.hides(conn, kind, f)? {
                count.dismissed += 1;
            } else {
                count.active += 1;
                if let Detail::UnmatchedEntry { playlist, .. } = &f.item.detail {
                    playlists.insert(*playlist);
                }
            }
        }
        if kind.section().in_badge() {
            badge += if kind == ItemKind::UnmatchedEntry {
                playlists.len()
            } else {
                count.active
            };
        }
        let section = sections
            .iter_mut()
            .find(|s| s.section == kind.section())
            .expect("every kind has a section");
        section.active += count.active;
        section.dismissed += count.dismissed;
        section.kinds.push(count);
    }
    let not_read_yet_bytes: i64 = conn.query_row(
        "SELECT coalesce(sum(size), 0) FROM song
         WHERE status = 'present' AND is_cloud_only AND tags_state = 'pending'",
        [],
        |r| r.get(0),
    )?;
    Ok(Overview {
        badge,
        dismissed: sections.iter().map(|s| s.dismissed).sum(),
        sections,
        not_read_yet_bytes: u64::try_from(not_read_yet_bytes).unwrap_or(0),
    })
}

/// One kind's items (active or dismissed), `limit` of them from `offset`, in the order
/// the Crate lists them.
pub fn items(
    library: &Library,
    kind: ItemKind,
    show: Show,
    offset: usize,
    limit: usize,
) -> Result<ItemPage, CrateError> {
    let conn = library.conn();
    let dismissals = Dismissals::load(conn)?;
    let mut total = 0;
    let mut page = Vec::new();
    for f in collect(library, kind)? {
        let dismissed = dismissals.hides(conn, kind, &f)?;
        if dismissed != (show == Show::Dismissed) {
            continue;
        }
        if total >= offset && page.len() < limit {
            let mut item = f.item;
            item.dismissed = dismissed;
            page.push(item);
        }
        total += 1;
    }
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for id in page.iter().flat_map(|i| i.detail.songs()) {
        if seen.insert(id)
            && let Some(row) = songs::song(library, id)?
        {
            rows.push(row);
        }
    }
    Ok(ItemPage {
        kind,
        total,
        offset,
        items: page,
        songs: rows,
    })
}

/// Every active (not dismissed) Not read yet Song, in the Crate's order: what
/// **Download & read** reads when nothing is selected ([`crate::scan::plan_download`]).
pub fn not_read_yet_songs(library: &Library) -> Result<Vec<SongId>, CrateError> {
    let conn = library.conn();
    let dismissals = Dismissals::load(conn)?;
    let mut songs = Vec::new();
    for f in collect(library, ItemKind::NotReadYet)? {
        if let Detail::Song { song } = f.item.detail
            && !dismissals.hides(conn, ItemKind::NotReadYet, &f)?
        {
            songs.push(song);
        }
    }
    Ok(songs)
}

/// The stored dismissals, by kind and subject.
struct Dismissals(HashMap<(String, String), Vec<u8>>);

impl Dismissals {
    fn load(conn: &Connection) -> rusqlite::Result<Self> {
        let mut stmt = conn.prepare("SELECT kind, subject, fingerprint FROM crate_dismissal")?;
        let rows = stmt.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?;
        Ok(Self(rows.collect::<Result<_, _>>()?))
    }

    /// Whether `found` is dismissed: a dismissal whose fingerprint still matches.
    fn hides(&self, conn: &Connection, kind: ItemKind, found: &Found) -> rusqlite::Result<bool> {
        if self.0.is_empty() {
            return Ok(false);
        }
        let key = (kind.as_str().to_owned(), found.item.subject.clone());
        match self.0.get(&key) {
            None => Ok(false),
            Some(stored) => Ok(*stored == found.basis.fingerprint(conn)?),
        }
    }
}

/// Records the first scan's time unless one is recorded already, inside the scan's
/// transaction. Songs first seen later are New.
pub(crate) fn note_first_scan(conn: &Connection, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO library_setting (key, value) VALUES (?1, ?2)",
        rusqlite::params![FIRST_SCAN_SETTING, now.to_string()],
    )?;
    Ok(())
}

/// When the Library's first scan ran, if it has.
fn first_scan_at(conn: &Connection) -> rusqlite::Result<Option<i64>> {
    let value: Option<String> = conn
        .query_row(
            "SELECT value FROM library_setting WHERE key = ?1",
            [FIRST_SCAN_SETTING],
            |r| r.get(0),
        )
        .optional()?;
    Ok(value.and_then(|v| v.trim().parse().ok()))
}

fn song_id(bytes: &[u8]) -> Option<SongId> {
    Uuid::from_slice(bytes).ok().map(SongId)
}
