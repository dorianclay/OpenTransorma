//! The Queue: the ordered list of Songs the player works through on this device
//! (docs/spec/queue-and-playback.md, "The Queue").
//!
//! [`Queue`] is the pure model: entries, the current one, shuffle and repeat. It plays
//! nothing. [`QueueController`] drives a [`Player`](crate::playback::Player) from it,
//! and [`QueueStore`] saves it in app-data, per device.

mod controller;
pub mod order;
mod shuffle;
mod store;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::playback::GainMode;

pub use controller::{
    Availability, QueueController, QueueEvent, QueueStatus, SkipReason, SongFiles,
};
pub use shuffle::ShuffleRng;
pub use store::{QueueStore, SavedQueue};

/// How many played Songs stay above the current one. The full record is Listening
/// History.
pub const PLAYED_KEPT: usize = 50;

/// A Song's id in the Library Database (`song.id`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SongId(pub Uuid);

/// One entry in the Queue. The same Song can be in the Queue several times, each with
/// its own entry id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EntryId(Uuid);

impl EntryId {
    fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

/// What a Queue was started from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum QueueSource {
    /// An Album, by its key (`album.key`).
    Album {
        key: String,
    },
    /// A Playlist, by its id.
    Playlist {
        id: Uuid,
    },
    /// A Playlist folder (every Playlist inside it), by its id.
    PlaylistFolder {
        id: Uuid,
    },
    /// A Facet value: an Artist, Genre or Style, by its key.
    Artist {
        key: String,
    },
    Genre {
        key: String,
    },
    Style {
        key: String,
    },
    /// A folder, relative to the Root Folder.
    Folder {
        path: String,
    },
    /// Search results, by the search text.
    Search {
        query: String,
    },
    /// Songs picked by hand: a selection, or one Song away from any list.
    Songs,
}

/// Where a Queue entry came from. v1 shows one list; a future two-tier Queue ("Next
/// up", then "Next from: …") can be built on this.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Origin {
    /// Added by the user with Play next or Add to Queue.
    User,
    /// From the list the Queue was started from.
    Source { from: QueueSource },
}

/// Something wrong with an entry, shown next to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EntryFlag {
    /// The Song is Missing; it was skipped.
    Missing,
}

/// A Song as handed to the Queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueSong {
    pub song: SongId,
    /// The Song's Artist, as a comparable key, so shuffle can spread Artists out.
    pub artist: Option<String>,
}

impl QueueSong {
    pub fn new(song: SongId, artist: Option<&str>) -> Self {
        Self {
            song,
            artist: artist.map(str::to_owned),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueEntry {
    pub id: EntryId,
    pub song: SongId,
    pub artist: Option<String>,
    pub origin: Origin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flag: Option<EntryFlag>,
}

impl QueueEntry {
    fn new(song: QueueSong, origin: Origin) -> Self {
        Self {
            id: EntryId::new(),
            song: song.song,
            artist: song.artist,
            origin,
            flag: None,
        }
    }
}

/// Repeat mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Repeat {
    #[default]
    Off,
    /// Repeat the whole Queue.
    All,
    /// Repeat the current Song.
    One,
}

/// Why the Queue moves on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advance {
    /// The current Song played to its end: repeat-one plays it again.
    Ended,
    /// The user (or a skipped Song) moves to the next one: repeat-one doesn't hold it.
    Skip,
}

/// One flat Queue.
///
/// Entries before the current one have been played (they stay, greyed out and
/// clickable, up to [`PLAYED_KEPT`] of them); the current one is playing or paused;
/// the rest are up next.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Queue {
    entries: Vec<QueueEntry>,
    /// `None` only when the Queue is empty.
    current: Option<usize>,
    repeat: Repeat,
    /// While shuffle is on: every entry in its unshuffled order, to restore it.
    shuffle: Option<Vec<EntryId>>,
    #[serde(skip)]
    undo: Option<Box<Undo>>,
}

/// The Queue as it was before Play replaced it.
#[derive(Debug, Clone, PartialEq)]
struct Undo {
    entries: Vec<QueueEntry>,
    current: Option<usize>,
    shuffle: Option<Vec<EntryId>>,
    position_ms: u64,
}

impl Queue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entries(&self) -> &[QueueEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current
    }

    pub fn current(&self) -> Option<&QueueEntry> {
        self.current.map(|i| &self.entries[i])
    }

    /// Songs already played, oldest first.
    pub fn played(&self) -> &[QueueEntry] {
        &self.entries[..self.current.unwrap_or(0)]
    }

    /// Songs after the current one.
    pub fn up_next(&self) -> &[QueueEntry] {
        self.current.map_or(&[][..], |c| &self.entries[c + 1..])
    }

    pub fn repeat(&self) -> Repeat {
        self.repeat
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle.is_some()
    }

    /// Whether [`Queue::undo_replace`] can restore a Queue.
    pub fn can_undo(&self) -> bool {
        self.undo.is_some()
    }

    /// Track or album gain for the entry at `index` (docs/spec/queue-and-playback.md,
    /// "Playback", step 3): album gain when it came from the Album the Queue was started
    /// from and the Queue isn't shuffled, track gain otherwise (Songs added with Play
    /// next or Add to Queue, other sources, shuffle).
    ///
    /// Reordering by hand keeps album gain: the Album's Songs still play at its
    /// loudness relative to one another.
    pub fn gain_mode_at(&self, index: usize) -> GainMode {
        let from_album = self.entries.get(index).is_some_and(|e| {
            matches!(
                e.origin,
                Origin::Source {
                    from: QueueSource::Album { .. }
                }
            )
        });
        if from_album && !self.shuffle() {
            GainMode::Album
        } else {
            GainMode::Track
        }
    }

    fn index_of(&self, id: EntryId) -> Option<usize> {
        self.entries.iter().position(|e| e.id == id)
    }

    /// Play: replaces the Queue with the whole `list`, in the order shown, with the
    /// Song at `start` current. `position_ms` is how far into the replaced Queue's
    /// current Song playback was, so undo can return there. Shuffle, when on, shuffles
    /// the rest of the new Queue. Does nothing if `list` is empty.
    pub fn replace(
        &mut self,
        list: Vec<QueueSong>,
        start: usize,
        source: QueueSource,
        position_ms: u64,
        rng: &mut ShuffleRng,
    ) {
        if list.is_empty() {
            return;
        }
        let start = start.min(list.len() - 1);
        self.save_undo(position_ms);
        self.entries = from_source(list, &source);
        self.current = Some(start);
        if self.shuffle.is_some() {
            self.shuffle = Some(self.ids());
            self.shuffle_up_next(rng);
        }
        self.trim_played();
    }

    /// Shuffle play: replaces the Queue with `list`, turns shuffle on and starts from a
    /// random Song, with every other Song shuffled after it.
    pub fn shuffle_play(
        &mut self,
        list: Vec<QueueSong>,
        source: QueueSource,
        position_ms: u64,
        rng: &mut ShuffleRng,
    ) {
        if list.is_empty() {
            return;
        }
        self.save_undo(position_ms);
        self.entries = from_source(list, &source);
        self.shuffle = Some(self.ids());
        let first = rng.below(self.entries.len());
        let entry = self.entries.remove(first);
        self.entries.insert(0, entry);
        self.current = Some(0);
        self.shuffle_up_next(rng);
    }

    /// Keeps the Queue being replaced for undo. An empty Queue leaves nothing to undo,
    /// so the UI offers no "Queue replaced · Undo" for the first Play.
    fn save_undo(&mut self, position_ms: u64) {
        if self.entries.is_empty() {
            self.undo = None;
            self.current = None;
            return;
        }
        self.undo = Some(Box::new(Undo {
            entries: std::mem::take(&mut self.entries),
            current: self.current.take(),
            shuffle: self.shuffle.clone(),
            position_ms,
        }));
    }

    /// "Queue replaced · Undo": brings back the Queue that the last Play replaced.
    /// Returns how far into its current Song playback was, or `None` if there is
    /// nothing to undo. Any other change to the Queue's entries clears the undo.
    pub fn undo_replace(&mut self) -> Option<u64> {
        let undo = self.undo.take()?;
        self.entries = undo.entries;
        self.current = undo.current;
        self.shuffle = undo.shuffle;
        Some(undo.position_ms)
    }

    /// Play next: inserts `songs` right after the current Song. In an empty Queue the
    /// first of them becomes current.
    pub fn play_next(&mut self, songs: Vec<QueueSong>) {
        let at = self.current.map_or(0, |c| c + 1);
        let new: Vec<QueueEntry> = songs
            .into_iter()
            .map(|s| QueueEntry::new(s, Origin::User))
            .collect();
        if let Some(order) = &mut self.shuffle {
            // Unshuffled, they also come right after the current Song.
            let after = self
                .current
                .and_then(|c| order.iter().position(|id| *id == self.entries[c].id))
                .map_or(0, |p| p + 1);
            order.splice(after..after, new.iter().map(|e| e.id));
        }
        self.entries.splice(at..at, new);
        self.edited();
    }

    /// Add to Queue: appends `songs` to the end. In an empty Queue the first of them
    /// becomes current.
    pub fn add(&mut self, songs: Vec<QueueSong>) {
        let new = songs.into_iter().map(|s| QueueEntry::new(s, Origin::User));
        let start = self.entries.len();
        self.entries.extend(new);
        if let Some(order) = &mut self.shuffle {
            order.extend(self.entries[start..].iter().map(|e| e.id));
        }
        self.edited();
    }

    /// Removes an entry. Removing the current one makes the next one current (or the
    /// previous one, at the end of the Queue). Returns whether it was there.
    pub fn remove(&mut self, id: EntryId) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        self.entries.remove(i);
        if let Some(order) = &mut self.shuffle {
            order.retain(|e| *e != id);
        }
        self.current = match self.current {
            _ if self.entries.is_empty() => None,
            Some(c) if i < c || c == self.entries.len() => Some(c - 1),
            other => other,
        };
        self.edited();
        true
    }

    /// Moves an entry to `to` (an index in the Queue after the move). The current Song
    /// stays current. Returns whether the entry was there.
    pub fn move_entry(&mut self, id: EntryId, to: usize) -> bool {
        let Some(from) = self.index_of(id) else {
            return false;
        };
        let current = self.current().map(|e| e.id);
        let entry = self.entries.remove(from);
        self.entries.insert(to.min(self.entries.len()), entry);
        self.current = current.and_then(|c| self.index_of(c));
        self.edited();
        true
    }

    /// Makes an entry current, played or not (the Queue is clickable). Returns whether
    /// it was there.
    pub fn jump_to(&mut self, id: EntryId) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        self.current = Some(i);
        self.trim_played();
        true
    }

    /// The entry that plays after the current one, following repeat: the current one
    /// again under repeat-one when it ended, the first one under repeat-all at the end
    /// of the Queue, and `None` at the end otherwise.
    ///
    /// This is the one place "the next Song" is decided.
    pub fn next_index(&self, why: Advance) -> Option<usize> {
        let current = self.current?;
        if why == Advance::Ended && self.repeat == Repeat::One {
            Some(current)
        } else if current + 1 < self.entries.len() {
            Some(current + 1)
        } else if self.repeat == Repeat::All {
            Some(0)
        } else {
            None
        }
    }

    /// Up to `n` entries that will play after the current one, in order, as far as the
    /// Queue and repeat-all go (not counting repeat-one).
    pub fn lookahead(&self, n: usize) -> Vec<&QueueEntry> {
        let Some(current) = self.current else {
            return Vec::new();
        };
        let len = self.entries.len();
        (1..len)
            .map(|k| current + k)
            .filter_map(|i| match i < len {
                true => Some(i),
                false if self.repeat == Repeat::All => Some(i - len),
                false => None,
            })
            .take(n)
            .map(|i| &self.entries[i])
            .collect()
    }

    /// Moves to the next entry (see [`Queue::next_index`]). Returns `false` at the end
    /// of the Queue, where playback stops; the last Song stays current.
    pub fn advance(&mut self, why: Advance) -> bool {
        match self.next_index(why) {
            Some(next) => {
                self.current = Some(next);
                self.trim_played();
                true
            }
            None => false,
        }
    }

    /// Moves back to the previous entry. Returns `false` at the start of the Queue.
    pub fn previous(&mut self) -> bool {
        match self.current {
            Some(c) if c > 0 => {
                self.current = Some(c - 1);
                true
            }
            _ => false,
        }
    }

    pub fn set_repeat(&mut self, repeat: Repeat) {
        self.repeat = repeat;
    }

    /// Shuffle on reorders the Songs after the current one, in place; shuffle off puts
    /// them back in their original order. Played Songs never move.
    pub fn set_shuffle(&mut self, on: bool, rng: &mut ShuffleRng) {
        match (on, self.shuffle.take()) {
            (true, None) => {
                self.shuffle = Some(self.ids());
                self.shuffle_up_next(rng);
            }
            (false, Some(order)) => {
                let rank: std::collections::HashMap<EntryId, usize> =
                    order.iter().enumerate().map(|(i, id)| (*id, i)).collect();
                if let Some(c) = self.current {
                    self.entries[c + 1..]
                        .sort_by_key(|e| rank.get(&e.id).copied().unwrap_or(usize::MAX));
                }
            }
            (_, unchanged) => self.shuffle = unchanged,
        }
    }

    /// Flags an entry, for example as Missing.
    pub fn flag(&mut self, id: EntryId, flag: EntryFlag) {
        if let Some(i) = self.index_of(id) {
            self.entries[i].flag = Some(flag);
        }
    }

    fn shuffle_up_next(&mut self, rng: &mut ShuffleRng) {
        let Some(c) = self.current else {
            return;
        };
        let rest = &self.entries[c + 1..];
        let artists: Vec<Option<&str>> = rest.iter().map(|e| e.artist.as_deref()).collect();
        let order = shuffle::spread_order(&artists, self.entries[c].artist.as_deref(), rng);
        let mut rest: Vec<Option<QueueEntry>> = self.entries.drain(c + 1..).map(Some).collect();
        self.entries.extend(
            order
                .into_iter()
                .map(|i| rest[i].take().expect("a permutation")),
        );
    }

    /// Keeps at most [`PLAYED_KEPT`] played Songs. Under repeat-all, older ones move to
    /// the end of the Queue instead, since they will play again.
    fn trim_played(&mut self) {
        let Some(c) = self.current else {
            return;
        };
        let Some(excess) = c.checked_sub(PLAYED_KEPT).filter(|e| *e > 0) else {
            return;
        };
        if self.repeat == Repeat::All {
            self.entries.rotate_left(excess);
        } else {
            let dropped: Vec<EntryId> = self.entries.drain(..excess).map(|e| e.id).collect();
            if let Some(order) = &mut self.shuffle {
                order.retain(|id| !dropped.contains(id));
            }
        }
        self.current = Some(c - excess);
    }

    fn ids(&self) -> Vec<EntryId> {
        self.entries.iter().map(|e| e.id).collect()
    }

    /// After the user edits the entries: the Queue that Play replaced is gone for good.
    fn edited(&mut self) {
        self.undo = None;
        if self.current.is_none() && !self.entries.is_empty() {
            self.current = Some(0);
        }
    }
}

fn from_source(list: Vec<QueueSong>, source: &QueueSource) -> Vec<QueueEntry> {
    list.into_iter()
        .map(|s| {
            QueueEntry::new(
                s,
                Origin::Source {
                    from: source.clone(),
                },
            )
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// A Song whose id ends in `n`, by Artist `artist`.
    pub fn song(n: u8, artist: &str) -> QueueSong {
        QueueSong::new(SongId(Uuid::from_bytes([n; 16])), Some(artist))
    }

    /// Songs 1..=n, each by its own Artist.
    pub fn songs(n: u8) -> Vec<QueueSong> {
        (1..=n).map(|i| song(i, &format!("artist {i}"))).collect()
    }

    pub fn n(song: SongId) -> u8 {
        song.0.as_bytes()[0]
    }

    pub fn numbers(entries: &[QueueEntry]) -> Vec<u8> {
        entries.iter().map(|e| n(e.song)).collect()
    }

    pub fn album() -> QueueSource {
        QueueSource::Album { key: "a".into() }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;

    fn rng() -> ShuffleRng {
        ShuffleRng::seeded(42)
    }

    fn queue_of(n: u8, start: usize) -> Queue {
        let mut q = Queue::new();
        q.replace(songs(n), start, album(), 0, &mut rng());
        q
    }

    fn current(q: &Queue) -> u8 {
        n(q.current().unwrap().song)
    }

    #[test]
    fn play_replaces_the_queue_with_the_whole_list_starting_at_that_song() {
        let mut q = queue_of(3, 0);
        q.replace(songs(5), 2, album(), 0, &mut rng());

        assert_eq!(numbers(q.entries()), [1, 2, 3, 4, 5]);
        assert_eq!(current(&q), 3);
        assert_eq!(numbers(q.played()), [1, 2]);
        assert_eq!(numbers(q.up_next()), [4, 5]);
    }

    #[test]
    fn play_keeps_the_order_shown_for_genre_style_playlist_and_search() {
        // These lists arrive already in on-screen (or ranked) order.
        for source in [
            QueueSource::Genre { key: "g".into() },
            QueueSource::Style { key: "s".into() },
            QueueSource::Playlist { id: Uuid::nil() },
            QueueSource::Search { query: "q".into() },
            QueueSource::Songs,
        ] {
            let mut q = Queue::new();
            let list = vec![song(9, "x"), song(2, "y"), song(5, "z")];
            q.replace(list, 0, source, 0, &mut rng());
            assert_eq!(numbers(q.entries()), [9, 2, 5]);
        }
    }

    #[test]
    fn album_gain_only_for_album_songs_in_album_order() {
        let mut q = queue_of(3, 0);
        q.add(vec![song(9, "x")]);
        assert_eq!(q.gain_mode_at(0), GainMode::Album);
        assert_eq!(q.gain_mode_at(2), GainMode::Album);
        // Added by the user: not part of the Album.
        assert_eq!(q.gain_mode_at(3), GainMode::Track);
        assert_eq!(q.gain_mode_at(99), GainMode::Track);

        q.set_shuffle(true, &mut rng());
        assert_eq!(q.gain_mode_at(0), GainMode::Track);
        q.set_shuffle(false, &mut rng());
        assert_eq!(q.gain_mode_at(0), GainMode::Album);

        let mut folder = Queue::new();
        let source = QueueSource::Folder { path: "x".into() };
        folder.replace(songs(2), 0, source, 0, &mut rng());
        assert_eq!(folder.gain_mode_at(0), GainMode::Track);
    }

    #[test]
    fn play_with_an_empty_list_changes_nothing() {
        let mut q = queue_of(3, 1);
        let before = q.clone();
        q.replace(Vec::new(), 0, album(), 0, &mut rng());
        assert_eq!(q, before);
    }

    #[test]
    fn undo_brings_back_the_replaced_queue_and_position() {
        let mut q = queue_of(3, 1);
        q.replace(songs(5), 0, album(), 1234, &mut rng());
        assert!(q.can_undo());

        assert_eq!(q.undo_replace(), Some(1234));
        assert_eq!(numbers(q.entries()), [1, 2, 3]);
        assert_eq!(current(&q), 2);
        assert_eq!(q.undo_replace(), None);
    }

    #[test]
    fn replacing_an_empty_queue_leaves_nothing_to_undo() {
        let mut q = Queue::new();
        q.replace(songs(3), 0, album(), 0, &mut rng());
        assert!(!q.can_undo());

        let mut q = Queue::new();
        q.shuffle_play(songs(3), album(), 0, &mut rng());
        assert!(!q.can_undo());
        assert_eq!(q.len(), 3);
    }

    #[test]
    fn editing_the_queue_clears_the_undo() {
        let mut q = queue_of(3, 1);
        q.replace(songs(5), 0, album(), 0, &mut rng());
        q.add(vec![song(9, "x")]);
        assert!(!q.can_undo());
        assert_eq!(q.undo_replace(), None);
    }

    #[test]
    fn play_next_inserts_right_after_the_current_song() {
        let mut q = queue_of(4, 1);
        q.play_next(vec![song(8, "x"), song(9, "y")]);
        assert_eq!(numbers(q.entries()), [1, 2, 8, 9, 3, 4]);
        assert_eq!(current(&q), 2);
    }

    #[test]
    fn add_to_queue_appends_to_the_end() {
        let mut q = queue_of(3, 0);
        q.add(vec![song(9, "x")]);
        assert_eq!(numbers(q.entries()), [1, 2, 3, 9]);
    }

    #[test]
    fn adding_to_an_empty_queue_makes_the_first_song_current() {
        let mut q = Queue::new();
        assert_eq!(q.current(), None);
        q.add(vec![song(7, "x"), song(8, "y")]);
        assert_eq!(current(&q), 7);

        let mut q = Queue::new();
        q.play_next(vec![song(7, "x")]);
        assert_eq!(current(&q), 7);
    }

    #[test]
    fn each_entry_records_its_origin() {
        let source = QueueSource::Playlist { id: Uuid::nil() };
        let mut q = Queue::new();
        q.replace(songs(2), 0, source.clone(), 0, &mut rng());
        q.play_next(vec![song(8, "x")]);
        q.add(vec![song(9, "y")]);

        let origins: Vec<&Origin> = q.entries().iter().map(|e| &e.origin).collect();
        let from_source = Origin::Source { from: source };
        assert_eq!(
            origins,
            [&from_source, &Origin::User, &from_source, &Origin::User]
        );
    }

    #[test]
    fn origins_serialize_with_their_source() {
        let origin = Origin::Source {
            from: QueueSource::Folder {
                path: "Music/Jazz".into(),
            },
        };
        let json = serde_json::to_value(&origin).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "type": "source", "from": { "kind": "folder", "path": "Music/Jazz" } })
        );
        assert_eq!(serde_json::from_value::<Origin>(json).unwrap(), origin);
        assert_eq!(
            serde_json::to_value(Origin::User).unwrap(),
            serde_json::json!({ "type": "user" })
        );
    }

    #[test]
    fn the_queue_is_reorderable_and_the_current_song_stays_current() {
        let mut q = queue_of(5, 1);
        let last = q.entries()[4].id;
        q.move_entry(last, 0);
        assert_eq!(numbers(q.entries()), [5, 1, 2, 3, 4]);
        assert_eq!(current(&q), 2);

        let current_id = q.current().unwrap().id;
        q.move_entry(current_id, 4);
        assert_eq!(numbers(q.entries()), [5, 1, 3, 4, 2]);
        assert_eq!(current(&q), 2);
    }

    #[test]
    fn removing_an_entry_keeps_the_right_song_current() {
        let mut q = queue_of(4, 2);
        q.remove(q.entries()[0].id);
        assert_eq!(current(&q), 3);
        // Removing the current Song makes the next one current…
        q.remove(q.current().unwrap().id);
        assert_eq!(current(&q), 4);
        // …or the previous one at the end.
        q.remove(q.current().unwrap().id);
        assert_eq!(current(&q), 2);
        q.remove(q.current().unwrap().id);
        assert_eq!(q.current(), None);
        assert!(q.is_empty());
    }

    #[test]
    fn played_songs_stay_above_the_current_one_and_are_clickable() {
        let mut q = queue_of(4, 0);
        q.advance(Advance::Ended);
        q.advance(Advance::Ended);
        assert_eq!(numbers(q.played()), [1, 2]);

        let first = q.entries()[0].id;
        assert!(q.jump_to(first));
        assert_eq!(current(&q), 1);
        assert_eq!(numbers(q.entries()), [1, 2, 3, 4]);
        assert_eq!(numbers(q.up_next()), [2, 3, 4]);
    }

    #[test]
    fn only_the_last_50_played_songs_are_kept() {
        let mut q = queue_of(100, 0);
        while q.advance(Advance::Ended) {}

        assert_eq!(q.played().len(), PLAYED_KEPT);
        assert_eq!(n(q.played()[0].song), 50);
        assert_eq!(current(&q), 100);
    }

    #[test]
    fn starting_far_into_a_list_keeps_only_50_songs_above() {
        let q = queue_of(100, 80);
        assert_eq!(q.played().len(), PLAYED_KEPT);
        assert_eq!(n(q.played()[0].song), 31);
        assert_eq!(current(&q), 81);
    }

    #[test]
    fn under_repeat_all_old_played_songs_move_to_the_end_instead() {
        let mut q = queue_of(60, 0);
        q.set_repeat(Repeat::All);
        let mut heard = vec![current(&q)];
        for _ in 0..130 {
            assert!(q.advance(Advance::Ended));
            assert!(q.played().len() <= PLAYED_KEPT);
            heard.push(current(&q));
        }
        // Every Song plays in order, around and around.
        let expected: Vec<u8> = (0..131).map(|i| (i % 60) as u8 + 1).collect();
        assert_eq!(heard, expected);
        assert_eq!(q.len(), 60);
    }

    #[test]
    fn at_the_end_of_the_queue_playback_stops() {
        let mut q = queue_of(2, 0);
        assert!(q.advance(Advance::Ended));
        assert!(!q.advance(Advance::Ended));
        assert!(!q.advance(Advance::Skip));
        assert_eq!(current(&q), 2);
        assert_eq!(q.next_index(Advance::Ended), None);
    }

    #[test]
    fn repeat_all_wraps_back_to_the_start() {
        let mut q = queue_of(2, 1);
        q.set_repeat(Repeat::All);
        assert!(q.advance(Advance::Ended));
        assert_eq!(current(&q), 1);
    }

    #[test]
    fn repeat_one_plays_the_song_again_but_skipping_moves_on() {
        let mut q = queue_of(2, 0);
        q.set_repeat(Repeat::One);
        assert!(q.advance(Advance::Ended));
        assert_eq!(current(&q), 1);
        assert!(q.advance(Advance::Skip));
        assert_eq!(current(&q), 2);
        // Repeat-one at the end of the Queue still repeats.
        assert!(q.advance(Advance::Ended));
        assert_eq!(current(&q), 2);
        assert!(!q.advance(Advance::Skip));
    }

    #[test]
    fn previous_goes_back_one_entry() {
        let mut q = queue_of(3, 1);
        assert!(q.previous());
        assert_eq!(current(&q), 1);
        assert!(!q.previous());
    }

    #[test]
    fn lookahead_follows_the_queue_and_repeat_all() {
        let mut q = queue_of(4, 2);
        assert_eq!(
            q.lookahead(2).iter().map(|e| n(e.song)).collect::<Vec<_>>(),
            [4]
        );
        q.set_repeat(Repeat::All);
        assert_eq!(
            q.lookahead(2).iter().map(|e| n(e.song)).collect::<Vec<_>>(),
            [4, 1]
        );
    }

    #[test]
    fn shuffle_reorders_only_the_rest_of_the_queue_in_place() {
        let mut q = queue_of(20, 5);
        let before = numbers(q.entries());
        q.set_shuffle(true, &mut rng());

        assert!(q.shuffle());
        assert_eq!(numbers(q.played()), before[..5]);
        assert_eq!(current(&q), 6);
        let mut rest = numbers(q.up_next());
        assert_ne!(rest, before[6..]);
        rest.sort_unstable();
        assert_eq!(rest, before[6..]);
    }

    #[test]
    fn shuffle_is_deterministic_for_a_seed() {
        let shuffled = |seed| {
            let mut q = queue_of(20, 0);
            q.set_shuffle(true, &mut ShuffleRng::seeded(seed));
            numbers(q.entries())
        };
        assert_eq!(shuffled(1), shuffled(1));
        assert_ne!(shuffled(1), shuffled(2));
    }

    #[test]
    fn shuffle_off_restores_the_original_order() {
        let mut q = queue_of(10, 2);
        q.set_shuffle(true, &mut rng());
        q.advance(Advance::Ended);
        let playing = current(&q);
        q.set_shuffle(false, &mut rng());

        assert!(!q.shuffle());
        assert_eq!(current(&q), playing);
        let mut expected: Vec<u8> = (1..=10)
            .filter(|s| !numbers(q.played()).contains(s) && *s != playing)
            .collect();
        expected.sort_unstable();
        assert_eq!(numbers(q.up_next()), expected);
    }

    #[test]
    fn shuffle_off_right_away_gives_back_the_exact_queue() {
        let mut q = queue_of(10, 2);
        let before = q.entries().to_vec();
        q.set_shuffle(true, &mut rng());
        q.set_shuffle(false, &mut rng());
        assert_eq!(q.entries(), before);
    }

    #[test]
    fn songs_added_while_shuffled_keep_their_place_when_shuffle_is_turned_off() {
        let mut q = queue_of(5, 0);
        q.set_shuffle(true, &mut rng());
        q.play_next(vec![song(8, "x")]);
        q.add(vec![song(9, "y")]);
        q.set_shuffle(false, &mut rng());
        assert_eq!(numbers(q.entries()), [1, 8, 2, 3, 4, 5, 9]);
    }

    #[test]
    fn shuffle_spreads_artists_out() {
        let mut list = Vec::new();
        for i in 0..12u8 {
            list.push(song(i + 1, ["a", "b", "c"][usize::from(i % 3)]));
        }
        // Grouped by Artist, as an Artist page might list them.
        list.sort_by(|x, y| x.artist.cmp(&y.artist));
        for seed in 0..50 {
            let mut q = Queue::new();
            q.replace(list.clone(), 0, album(), 0, &mut rng());
            q.set_shuffle(true, &mut ShuffleRng::seeded(seed));
            for pair in q.entries().windows(2) {
                assert_ne!(pair[0].artist, pair[1].artist, "seed {seed}");
            }
        }
    }

    #[test]
    fn play_while_shuffled_shuffles_the_rest_of_the_new_queue() {
        let mut q = queue_of(3, 0);
        q.set_shuffle(true, &mut rng());
        q.replace(songs(20), 3, album(), 0, &mut rng());

        assert!(q.shuffle());
        assert_eq!(numbers(q.played()), [1, 2, 3]);
        assert_eq!(current(&q), 4);
        assert_ne!(numbers(q.up_next()), (5..=20).collect::<Vec<u8>>());
        q.set_shuffle(false, &mut rng());
        assert_eq!(numbers(q.entries()), (1..=20).collect::<Vec<u8>>());
    }

    #[test]
    fn shuffle_play_starts_from_a_random_song_with_everything_else_after_it() {
        let mut q = Queue::new();
        q.shuffle_play(songs(20), album(), 0, &mut rng());

        assert!(q.shuffle());
        assert!(q.played().is_empty());
        assert_eq!(q.len(), 20);
        let mut all = numbers(q.entries());
        assert_ne!(all, (1..=20).collect::<Vec<u8>>());
        all.sort_unstable();
        assert_eq!(all, (1..=20).collect::<Vec<u8>>());
    }

    #[test]
    fn undo_restores_the_shuffle_state_too() {
        let mut q = queue_of(5, 0);
        q.shuffle_play(songs(10), album(), 0, &mut rng());
        q.undo_replace();
        assert!(!q.shuffle());
        assert_eq!(numbers(q.entries()), [1, 2, 3, 4, 5]);
    }
}
