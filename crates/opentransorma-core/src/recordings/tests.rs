use std::path::PathBuf;
use std::time::Instant;

use uuid::Uuid;

use super::*;
use crate::app_data::AppData;

struct Fixture {
    _dir: tempfile::TempDir,
    music: PathBuf,
    library: Library,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let app = AppData::at(dir.path().join("app-data"));
    let music = dir.path().join("Music");
    std::fs::create_dir(&music).unwrap();
    let library = Library::create(&app, &music).unwrap();
    Fixture {
        music: library.root_folder().to_owned(),
        library,
        _dir: dir,
    }
}

/// A Song as the tag readers record it.
#[derive(Clone)]
struct Song {
    title: &'static str,
    artist: &'static str,
    album: Option<&'static str>,
    compilation: bool,
    isrc: Option<&'static str>,
    duration_ms: Option<i64>,
}

fn song(title: &'static str, artist: &'static str) -> Song {
    Song {
        title,
        artist,
        album: None,
        compilation: false,
        isrc: None,
        duration_ms: Some(200_000),
    }
}

impl Song {
    fn on(mut self, album: &'static str) -> Self {
        self.album = Some(album);
        self
    }
    fn isrc(mut self, isrc: &'static str) -> Self {
        self.isrc = Some(isrc);
        self
    }
    fn lasting(mut self, ms: i64) -> Self {
        self.duration_ms = Some(ms);
        self
    }
    fn compilation(mut self) -> Self {
        self.compilation = true;
        self
    }
}

impl Fixture {
    fn conn(&self) -> &Connection {
        self.library.conn()
    }

    /// Records a Song and derives it, as the tag readers do.
    fn add(&self, song: Song) -> SongId {
        let id = Uuid::now_v7();
        self.conn()
            .execute(
                "INSERT INTO song (id, root_folder_id, rel_path, tags_state, first_seen_at,
                                   last_seen_at, title, album, is_compilation, isrc, duration_ms)
                 VALUES (?1, 1, ?2, 'read', 0, 0, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id.as_bytes(),
                    format!("{id}.flac"),
                    song.title,
                    song.album,
                    song.compilation,
                    song.isrc,
                    song.duration_ms
                ],
            )
            .unwrap();
        for (field, value) in [
            ("TITLE", Some(song.title)),
            ("ARTIST", Some(song.artist)),
            ("ALBUM", song.album),
        ] {
            if let Some(value) = value {
                self.conn()
                    .execute(
                        "INSERT INTO tag (song_id, field, ord, value) VALUES (?1, ?2, 0, ?3)",
                        params![id.as_bytes(), field, value],
                    )
                    .unwrap();
            }
        }
        self.derive(&[id.as_bytes().to_vec()]);
        SongId(id)
    }

    fn derive(&self, ids: &[Vec<u8>]) {
        let tx = self.conn().unchecked_transaction().unwrap();
        crate::facets::derive_songs(&tx, ids).unwrap();
        regroup_songs(&tx, ids).unwrap();
        tx.commit().unwrap();
    }

    fn recording(&self, song: SongId) -> Option<i64> {
        self.conn()
            .query_row(
                "SELECT recording_id FROM song WHERE id = ?1",
                [song.0.as_bytes()],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn same(&self, a: SongId, b: SongId) -> bool {
        let (ra, rb) = (self.recording(a), self.recording(b));
        assert!(ra.is_some() && rb.is_some(), "every Song has a Recording");
        ra == rb
    }

    fn album_titles(&self, song: SongId) -> Vec<String> {
        other_albums(&self.library, song)
            .unwrap()
            .into_iter()
            .map(|a| a.title)
            .collect()
    }

    fn suggested(&self) -> Vec<(SongId, SongId)> {
        suggestions(&self.library)
            .unwrap()
            .into_iter()
            .map(|s| (s.song, s.other))
            .collect()
    }

    /// Every Song's Recording, by Song id.
    fn grouping(&self) -> Vec<(Vec<u8>, Option<i64>)> {
        self.conn()
            .prepare("SELECT id, recording_id FROM song ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }
}

fn sorted(mut ids: Vec<SongId>) -> Vec<SongId> {
    ids.sort_by_key(|s| s.0);
    ids
}

#[test]
fn isrcs_are_compared_without_case_hyphens_or_spaces() {
    assert_eq!(
        normalize_isrc(" gb-aht-24-00001 ").as_deref(),
        Some("GBAHT2400001")
    );
    assert_eq!(
        normalize_isrc("GBAHT2400001").as_deref(),
        Some("GBAHT2400001")
    );
    for placeholder in [
        "",
        "0",
        "000000000000",
        "GBAHT240000",
        "GBAHT24000012",
        "GBAHT24ABCDE",
    ] {
        assert_eq!(normalize_isrc(placeholder), None, "{placeholder:?}");
    }
}

#[test]
fn songs_sharing_an_isrc_show_each_others_albums() {
    let f = fixture();
    let single = f.add(
        song("Espresso", "Sabrina Carpenter")
            .on("Espresso")
            .isrc("USUM72401991"),
    );
    let album = f.add(
        song("Espresso", "Sabrina Carpenter")
            .on("Short n' Sweet")
            .isrc("us-um7-24-01991"),
    );
    let compilation = f.add(
        song("Espresso", "Sabrina Carpenter")
            .on("Now That's What I Call Music! 118")
            .compilation()
            .isrc("USUM7 2401991"),
    );
    let other = f.add(song("Please Please Please", "Sabrina Carpenter").isrc("USUM72405001"));

    assert!(f.same(single, album) && f.same(album, compilation));
    assert!(!f.same(single, other));
    assert_eq!(
        f.album_titles(single),
        ["Now That's What I Call Music! 118", "Short n' Sweet"]
    );
    assert_eq!(f.album_titles(compilation), ["Espresso", "Short n' Sweet"]);
    assert_eq!(
        sorted(recording_songs(&f.library, single).unwrap()),
        sorted(vec![album, compilation])
    );
    assert!(f.album_titles(other).is_empty());
    assert!(recording_songs(&f.library, other).unwrap().is_empty());
    // Already one Recording: nothing to suggest.
    assert!(f.suggested().is_empty());
}

#[test]
fn placeholder_isrcs_group_nothing() {
    let f = fixture();
    let a = f.add(song("One", "A").isrc("000000000000"));
    let b = f.add(song("Two", "B").isrc("000000000000"));
    let c = f.add(song("Three", "C").isrc("0"));
    let d = f.add(song("Four", "D").isrc("0"));
    assert!(!f.same(a, b));
    assert!(!f.same(c, d));
}

#[test]
fn a_confirmed_suggestion_links_the_songs() {
    let f = fixture();
    let single = f.add(
        song("Von dutch", "Charli xcx")
            .on("Von dutch")
            .lasting(160_000),
    );
    let album = f.add(song("VON DUTCH", "Charli XCX").on("Brat").lasting(161_500));
    assert!(!f.same(single, album));

    let offered = suggestions(&f.library).unwrap();
    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0].title, "Von dutch");
    assert_eq!(offered[0].artist, "Charli xcx");
    assert_eq!(
        sorted(vec![offered[0].song, offered[0].other]),
        sorted(vec![single, album])
    );

    link(&f.library, offered[0].song, offered[0].other).unwrap();

    assert!(f.same(single, album));
    assert_eq!(f.album_titles(single), ["Brat"]);
    assert_eq!(
        decision(&f.library, album, single).unwrap(),
        Some(LinkKind::Link)
    );
    assert!(f.suggested().is_empty());
}

#[test]
fn remixes_and_edits_are_not_suggested() {
    let f = fixture();
    f.add(song("Rumble", "Skrillex").lasting(220_000));
    f.add(song("Rumble (VIP)", "Skrillex").lasting(225_000));
    // An edit tagged with the same Title is told apart by its duration.
    f.add(song("Rumble", "Skrillex").lasting(150_000));
    // Same Title, another Artist.
    f.add(song("Rumble", "Fred again..").lasting(220_000));
    assert!(f.suggested().is_empty());
}

#[test]
fn an_original_mix_is_suggested_with_the_plain_title() {
    let f = fixture();
    let a = f.add(song("Hey Hey (Original Mix)", "Dennis Ferrer").lasting(400_000));
    let b = f.add(song("Hey Hey", "Dennis Ferrer").lasting(401_000));
    let _club = f.add(song("Hey Hey (Original Club Mix)", "Dennis Ferrer").lasting(400_000));
    let _short = f.add(song("Hey Hey (Original Mix)", "Dennis Ferrer").lasting(200_000));
    assert_eq!(f.suggested(), [(a, b)]);
}

#[test]
fn remasters_are_suggested_with_the_original() {
    let f = fixture();
    let a = f.add(song("Heroes", "David Bowie").lasting(370_000));
    let b = f.add(song("Heroes (2017 Remaster)", "David Bowie").lasting(371_000));
    let c = f.add(song("Heroes - Remastered 2017", "David Bowie").lasting(369_000));
    let d = f.add(song("HÉROES (Album Version) [Remastered]", "David Bowie").lasting(370_500));
    // Punctuation still counts: a quoted Title is another key.
    f.add(song("\u{201c}Heroes\u{201d}", "David Bowie").lasting(370_000));
    assert_eq!(
        f.suggested(),
        [(a, b), (a, c), (a, d), (b, c), (b, d), (c, d)]
    );
    // The suggestion shows the first Song's Title as tagged.
    assert_eq!(suggestions(&f.library).unwrap()[0].title, "Heroes");
    link(&f.library, a, b).unwrap();
    link(&f.library, c, d).unwrap();
    assert_eq!(f.suggested(), [(a, c)]);
}

#[test]
fn live_remix_and_edit_labels_are_not_ignored() {
    let f = fixture();
    f.add(song("Song", "Band"));
    f.add(song("Song (Radio Edit)", "Band"));
    f.add(song("Song (Live)", "Band"));
    f.add(song("Song (Remix)", "Band"));
    f.add(song("Song - Extended Mix", "Band"));
    assert!(f.suggested().is_empty());
    // A remaster of the live version goes with the live version, not the studio one.
    let live = f.add(song("Song (Live) [Remastered]", "Band"));
    assert_eq!(f.suggested().len(), 1);
    assert_eq!(f.suggested()[0].1, live);
}

#[test]
fn a_remaster_is_still_told_apart_by_its_duration() {
    let f = fixture();
    f.add(song("Song", "Band").lasting(200_000));
    f.add(song("Song (Remastered)", "Band").lasting(240_000));
    assert!(f.suggested().is_empty());
}

#[test]
fn a_title_that_is_only_a_label_is_not_emptied() {
    let f = fixture();
    let a = f.add(song("(Remastered)", "Band"));
    let b = f.add(song("(remastered)", "Band"));
    f.add(song("Remastered", "Band"));
    assert_eq!(f.suggested(), [(a, b)]);
}

#[test]
fn the_artists_are_compared_as_a_set() {
    let f = fixture();
    let a = f.add(song("Baby again..", "Fred again.., Skrillex, Four Tet"));
    let b = f.add(song("Baby Again..", "Four Tet & Skrillex & Fred again.."));
    assert_eq!(f.suggested(), [(a, b)]);
}

#[test]
fn several_copies_are_offered_pairwise_until_linked() {
    let f = fixture();
    let a = f.add(song("Strobe", "deadmau5"));
    let b = f.add(song("Strobe", "deadmau5"));
    let c = f.add(song("Strobe", "deadmau5"));
    assert_eq!(f.suggested(), [(a, b), (a, c), (b, c)]);
    link(&f.library, a, b).unwrap();
    assert_eq!(f.suggested().len(), 1);
    link(&f.library, b, c).unwrap();
    assert!(f.same(a, c));
    assert!(f.suggested().is_empty());
}

#[test]
fn a_rejected_suggestion_is_not_offered_again() {
    let f = fixture();
    let a = f.add(song("Intro", "The xx"));
    let b = f.add(song("Intro", "The xx"));
    assert_eq!(f.suggested().len(), 1);
    unlink(&f.library, a, b).unwrap();
    assert!(f.suggested().is_empty());
    assert!(!f.same(a, b));
}

#[test]
fn an_unlink_beats_a_shared_isrc() {
    let f = fixture();
    let a = f.add(song("Midnight City", "M83").isrc("FRZ261100001"));
    let b = f.add(song("Midnight City", "M83").isrc("FRZ261100001"));
    let c = f.add(song("Midnight City", "M83").isrc("FRZ261100001"));
    assert!(f.same(a, b) && f.same(b, c));

    unlink(&f.library, a, b).unwrap();
    assert!(!f.same(a, b));
    // c joins the first group it can.
    assert!(f.same(a, c));
    assert_eq!(decision(&f.library, b, a).unwrap(), Some(LinkKind::Unlink));

    // Linking them again is the latest decision, and wins.
    link(&f.library, b, c).unwrap();
    assert!(f.same(a, b) && f.same(b, c));
    assert_eq!(decision(&f.library, a, b).unwrap(), None);
}

#[test]
fn forgetting_a_decision_makes_grouping_automatic_again() {
    let f = fixture();
    let a = f.add(song("Windowlicker", "Aphex Twin").isrc("GBBPW9900001"));
    let b = f.add(song("Windowlicker", "Aphex Twin").isrc("GBBPW9900001"));
    unlink(&f.library, a, b).unwrap();
    assert!(!f.same(a, b));
    assert!(forget(&f.library, b, a).unwrap());
    assert!(f.same(a, b));
    assert!(!forget(&f.library, a, b).unwrap());
}

/// Which Songs share a Recording, whatever the ids: each Song's set of peers.
fn partition(f: &Fixture, songs: &[SongId]) -> Vec<Vec<bool>> {
    songs
        .iter()
        .map(|&a| songs.iter().map(|&b| f.same(a, b)).collect())
        .collect()
}

#[test]
fn undoing_an_accepted_suggestion_brings_it_back() {
    let f = fixture();
    let a = f.add(song("Intro", "The xx"));
    let b = f.add(song("Intro", "The xx"));
    let offered = f.suggested();
    assert_eq!(offered.len(), 1);

    let undone = link(&f.library, a, b).unwrap();
    assert!(undone.removed.is_empty());
    assert!(f.same(a, b) && f.suggested().is_empty());

    undo(&f.library, &undone).unwrap();
    assert!(!f.same(a, b));
    assert_eq!(decision(&f.library, a, b).unwrap(), None);
    assert_eq!(f.suggested(), offered);
}

#[test]
fn undoing_a_rejected_suggestion_brings_it_back() {
    let f = fixture();
    let a = f.add(song("Intro", "The xx"));
    let b = f.add(song("Intro", "The xx"));
    let offered = f.suggested();

    let undone = unlink(&f.library, b, a).unwrap();
    assert!(f.suggested().is_empty());

    undo(&f.library, &undone).unwrap();
    assert_eq!(decision(&f.library, a, b).unwrap(), None);
    assert_eq!(f.suggested(), offered);
}

#[test]
fn undoing_an_unlink_puts_the_link_it_replaced_back() {
    let f = fixture();
    let a = f.add(song("Teardrop", "Massive Attack"));
    let b = f.add(song("Teardrop (Single)", "Massive Attack"));
    let c = f.add(song("Teardrop", "Massive Attack").isrc("GBAAA9800001"));
    let d = f.add(song("Teardrop", "Massive Attack").isrc("GBAAA9800001"));
    link(&f.library, a, b).unwrap();
    link(&f.library, b, c).unwrap();
    let all = [a, b, c, d];
    let before = partition(&f, &all);
    let decided = decision(&f.library, a, b).unwrap();

    // Unlinking a copy on the Song page replaces the link, and splits it off.
    let undone = unlink(&f.library, a, b).unwrap();
    assert_eq!(undone.removed.len(), 1);
    assert_eq!(undone.removed[0].kind, LinkKind::Link);
    assert!(!f.same(a, b));

    undo(&f.library, &undone).unwrap();
    assert_eq!(partition(&f, &all), before);
    assert_eq!(decision(&f.library, a, b).unwrap(), decided);
}

#[test]
fn undoing_a_link_puts_back_the_unlinks_it_removed() {
    let f = fixture();
    let a = f.add(song("Midnight City", "M83").isrc("FRZ261100001"));
    let b = f.add(song("Midnight City", "M83").isrc("FRZ261100001"));
    let c = f.add(song("Midnight City (Remix)", "M83"));
    unlink(&f.library, a, b).unwrap();
    link(&f.library, b, c).unwrap();
    let all = [a, b, c];
    let before = partition(&f, &all);

    // Linking a with c removes the unlink that kept a and b apart.
    let undone = link(&f.library, a, c).unwrap();
    assert_eq!(undone.removed.len(), 1);
    assert_eq!(decision(&f.library, a, b).unwrap(), None);
    assert!(f.same(a, b));

    undo(&f.library, &undone).unwrap();
    assert_eq!(decision(&f.library, a, b).unwrap(), Some(LinkKind::Unlink));
    assert_eq!(decision(&f.library, a, c).unwrap(), None);
    assert_eq!(partition(&f, &all), before);
}

#[test]
fn undo_skips_songs_no_longer_in_the_library() {
    let f = fixture();
    let a = f.add(song("Intro", "The xx"));
    let b = f.add(song("Intro", "The xx"));
    let c = f.add(song("Intro", "The xx"));
    link(&f.library, a, c).unwrap();
    let undone = unlink(&f.library, a, c).unwrap();
    f.conn()
        .execute("DELETE FROM song WHERE id = ?1", [c.0.as_bytes()])
        .unwrap();
    undo(&f.library, &undone).unwrap();
    assert_eq!(decision(&f.library, a, c).unwrap(), None);
    assert!(!f.same(a, b));
}

#[test]
fn a_link_survives_its_songs_losing_their_isrc() {
    let f = fixture();
    let a = f.add(song("Teardrop", "Massive Attack").isrc("GBAAA9800001"));
    let b = f.add(song("Teardrop", "Massive Attack").isrc("GBAAA9800001"));
    link(&f.library, a, b).unwrap();
    f.conn().execute("UPDATE song SET isrc = NULL", []).unwrap();
    f.derive(&[a.0.as_bytes().to_vec(), b.0.as_bytes().to_vec()]);
    assert!(f.same(a, b));
}

#[test]
fn a_changed_isrc_moves_a_song_to_another_recording() {
    let f = fixture();
    let a = f.add(song("A", "X").isrc("GBAAA0000001"));
    let b = f.add(song("B", "X").isrc("GBAAA0000001"));
    let c = f.add(song("C", "X").isrc("GBAAA0000002"));
    assert!(f.same(a, b));
    f.conn()
        .execute(
            "UPDATE song SET isrc = 'GBAAA0000002' WHERE id = ?1",
            [b.0.as_bytes()],
        )
        .unwrap();
    f.derive(&[b.0.as_bytes().to_vec()]);
    assert!(!f.same(a, b));
    assert!(f.same(b, c));
    // a kept its Recording id; no Recording is left without Songs.
    let empty: i64 = f
        .conn()
        .query_row(
            "SELECT count(*) FROM recording
             WHERE id NOT IN (SELECT recording_id FROM song WHERE recording_id IS NOT NULL)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(empty, 0);
}

#[test]
fn incremental_and_full_grouping_agree() {
    let f = fixture();
    let a = f.add(song("A", "X").isrc("GBAAA0000001"));
    let b = f.add(song("A", "X").isrc("GBAAA0000001"));
    let c = f.add(song("A", "X").isrc("GBAAA0000001"));
    let d = f.add(song("D", "X"));
    let e = f.add(song("E", "X"));
    unlink(&f.library, a, b).unwrap();
    link(&f.library, d, e).unwrap();
    link(&f.library, c, d).unwrap();
    let incremental = f.grouping();

    regroup_all(&f.library).unwrap();

    assert_eq!(f.grouping(), incremental);
    assert!(f.same(c, e));
}

#[test]
fn decisions_need_two_songs_of_the_library() {
    let f = fixture();
    let a = f.add(song("A", "X"));
    assert!(matches!(
        link(&f.library, a, a),
        Err(RecordingError::SameSong)
    ));
    let stranger = SongId(Uuid::now_v7());
    assert!(matches!(
        unlink(&f.library, a, stranger),
        Err(RecordingError::UnknownSong(id)) if id == stranger.0
    ));
}

#[test]
fn an_unlink_survives_rescans() {
    use crate::scan::{read_tags, scan};
    use crate::tags::tests::m4a_with_serato;

    let mut f = fixture();
    let device = Uuid::now_v7();
    // Both carry the ISRC GBAHT2400001.
    m4a_with_serato(&f.music, "Brat/03.m4a", "Club classics");
    m4a_with_serato(&f.music, "Singles/club classics.m4a", "Club classics");
    scan(&mut f.library, device).unwrap();
    read_tags(&f.library, |_| {}).unwrap();

    let id = |rel_path: &str| {
        let bytes: Vec<u8> = f
            .conn()
            .query_row("SELECT id FROM song WHERE rel_path = ?1", [rel_path], |r| {
                r.get(0)
            })
            .unwrap();
        SongId(Uuid::from_slice(&bytes).unwrap())
    };
    let (album, single) = (id("Brat/03.m4a"), id("Singles/club classics.m4a"));
    assert!(f.same(album, single), "grouped by ISRC when Tags are read");

    unlink(&f.library, album, single).unwrap();
    assert!(!f.same(album, single));

    // The files are read again: their Tags (ISRC included) are replaced.
    f.conn()
        .execute("UPDATE song SET tags_state = 'stale'", [])
        .unwrap();
    read_tags(&f.library, |_| {}).unwrap();
    let read: i64 = f
        .conn()
        .query_row(
            "SELECT count(*) FROM song WHERE tags_state = 'read' AND isrc_key = 'GBAHT2400001'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(read, 2);
    assert!(!f.same(album, single));

    scan(&mut f.library, device).unwrap();
    regroup_all(&f.library).unwrap();
    assert!(!f.same(album, single));
    // Same Title and Artists, but rejected.
    assert!(f.suggested().is_empty());
}

/// Run with `cargo test -p opentransorma-core --release -- --ignored --nocapture`.
#[test]
#[ignore = "groups 50k Songs; run by hand to measure"]
fn groups_50k_songs_in_seconds() {
    let f = fixture();
    let tx = f.conn().unchecked_transaction().unwrap();
    let mut ids = Vec::new();
    for n in 0..50_000 {
        let id = Uuid::now_v7();
        // Every 10th Song has a copy with the same ISRC; every 25th a same-titled one.
        let isrc = (n % 10 < 2).then(|| format!("GBAAA{:07}", n / 2));
        let title = if n % 25 == 1 {
            format!("Track {}", n - 1)
        } else {
            format!("Track {n}")
        };
        tx.execute(
            "INSERT INTO song (id, root_folder_id, rel_path, tags_state, first_seen_at,
                               last_seen_at, title, isrc, duration_ms)
             VALUES (?1, 1, ?2, 'read', 0, 0, ?3, ?4, 200000)",
            params![id.as_bytes(), format!("{n}.flac"), title, isrc],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO song_facet (song_id, facet, ord, value_key, value)
             VALUES (?1, 'artist', 0, ?2, ?3)",
            params![
                id.as_bytes(),
                format!("artist {}", n / 100),
                format!("Artist {}", n / 100)
            ],
        )
        .unwrap();
        ids.push(id.as_bytes().to_vec());
    }
    tx.commit().unwrap();

    let started = Instant::now();
    let tx = f.conn().unchecked_transaction().unwrap();
    for batch in ids.chunks(200) {
        regroup_songs(&tx, batch).unwrap();
    }
    tx.commit().unwrap();
    let incremental = started.elapsed();

    let started = Instant::now();
    regroup_all(&f.library).unwrap();
    let full = started.elapsed();

    let started = Instant::now();
    let offered = suggestions(&f.library).unwrap();
    let suggesting = started.elapsed();

    println!(
        "incremental, in batches of 200: {incremental:?}; full: {full:?}; suggestions: {suggesting:?}"
    );
    let recordings: i64 = f
        .conn()
        .query_row("SELECT count(*) FROM recording", [], |r| r.get(0))
        .unwrap();
    assert_eq!(recordings, 45_000);
    assert_eq!(offered.len(), 1_000);
    assert!(incremental.as_secs() < 30 && full.as_secs() < 10 && suggesting.as_secs() < 5);
}
