use std::time::Instant;

use uuid::Uuid;

use super::*;
use crate::app_data::AppData;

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
    Fixture { library, _dir: dir }
}

impl Fixture {
    fn conn(&self) -> &Connection {
        self.library.conn()
    }

    /// Records a Song (Artists joined with ", ") and derives it, as the tag readers do.
    fn add(&self, title: &str, artist: &str) -> SongId {
        self.add_on(title, artist, None)
    }

    fn add_on(&self, title: &str, artist: &str, album: Option<&str>) -> SongId {
        let id = Uuid::now_v7();
        self.conn()
            .execute(
                "INSERT INTO song (id, root_folder_id, rel_path, tags_state, first_seen_at,
                                   last_seen_at, title, album, duration_ms)
                 VALUES (?1, 1, ?2, 'read', 0, 0, ?3, ?4, 200000)",
                params![id.as_bytes(), format!("{id}.flac"), title, album],
            )
            .unwrap();
        for (field, value) in [
            ("TITLE", Some(title)),
            ("ARTIST", Some(artist)),
            ("ALBUM", album),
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
        let ids = [id.as_bytes().to_vec()];
        let tx = self.conn().unchecked_transaction().unwrap();
        crate::facets::derive_songs(&tx, &ids).unwrap();
        crate::recordings::regroup_songs(&tx, &ids).unwrap();
        tx.commit().unwrap();
        SongId(id)
    }

    fn suggested(&self) -> Vec<(SongId, SongId)> {
        suggestions(&self.library)
            .unwrap()
            .into_iter()
            .map(|s| (s.version, s.original))
            .collect()
    }

    fn versions(&self, song: SongId) -> Vec<(SongId, Option<String>, bool)> {
        other_versions(&self.library, song)
            .unwrap()
            .into_iter()
            .map(|v| (v.song, v.label, v.linked))
            .collect()
    }

    fn recording(&self, song: SongId) -> i64 {
        self.conn()
            .query_row(
                "SELECT recording_id FROM song WHERE id = ?1",
                [song.0.as_bytes()],
                |r| r.get(0),
            )
            .unwrap()
    }
}

#[test]
fn a_remix_is_suggested_as_a_version_of_its_original() {
    let f = fixture();
    let original = f.add("Midnight City", "M83");
    let remix = f.add("Midnight City (Eric Prydz Remix)", "M83, Eric Prydz");
    let live = f.add("Midnight City - Live", "M83");
    let _other_artist = f.add("Midnight City (Remix)", "Someone Else");
    let _unrelated = f.add("Midnight", "M83");

    let offered = suggestions(&f.library).unwrap();
    assert_eq!(offered.len(), 2, "{offered:?}");
    let pairs = f.suggested();
    assert!(pairs.contains(&(remix, original)));
    assert!(pairs.contains(&(live, original)));
    let remix_label = offered.iter().find(|s| s.version == remix).unwrap();
    assert_eq!(remix_label.label, "Eric Prydz Remix");
}

#[test]
fn the_remaster_rule_applies_first() {
    let f = fixture();
    let original = f.add("Song (Remastered 2011)", "Band");
    let edit = f.add("Song (Radio Edit) [2011 Remaster]", "Band");
    // A remaster and its original are the same Recording's business, not a version's.
    let _same = f.add("Song", "Band");
    let pairs = f.suggested();
    assert!(pairs.contains(&(edit, original)), "{pairs:?}");
    assert_eq!(pairs.len(), 2);
}

#[test]
fn an_original_mix_is_the_original_not_a_version() {
    let f = fixture();
    let original = f.add("Hey Hey (Original Mix)", "Dennis Ferrer");
    let plain = f.add("Hey Hey", "Dennis Ferrer");
    let club = f.add("Hey Hey (Original Club Mix)", "Dennis Ferrer");
    // Not versions of each other: the same Recording's business.
    assert!(
        crate::recordings::suggestions(&f.library)
            .unwrap()
            .iter()
            .any(|s| [s.song, s.other].contains(&original) && [s.song, s.other].contains(&plain))
    );
    let mut pairs = f.suggested();
    pairs.sort_by_key(|p| p.1.0);
    assert_eq!(pairs, [(club, original), (club, plain)]);
    let offered = suggestions(&f.library).unwrap();
    assert!(offered.iter().all(|s| s.label == "Original Club Mix"));
}

#[test]
fn versions_of_versions_are_not_suggested_with_each_other() {
    let f = fixture();
    let original = f.add("Song", "Band");
    let a = f.add("Song (Extended Mix)", "Band");
    let b = f.add("Song (Radio Edit)", "Band");
    let mut pairs = f.suggested();
    pairs.sort_by_key(|p| p.0.0);
    assert_eq!(pairs, [(a, original), (b, original)]);
}

#[test]
fn accepting_links_both_ways_and_stops_the_suggestion() {
    let f = fixture();
    let original = f.add_on("Song", "Band", Some("Album"));
    let remix = f.add_on("Song (Club Mix)", "Band", Some("Remixes"));
    let edit = f.add("Song (Radio Edit)", "Band");
    assert_eq!(f.suggested().len(), 2);

    link(&f.library, remix, original).unwrap();
    assert_eq!(f.suggested(), [(edit, original)]);
    assert_eq!(
        f.versions(original),
        [(remix, Some("Club Mix".into()), true)]
    );
    assert_eq!(f.versions(remix), [(original, None, true)]);
    let v = &other_versions(&f.library, remix).unwrap()[0];
    assert_eq!(v.album.as_ref().unwrap().title, "Album");

    // The edit, linked to the original too, is listed on the remix's page through it.
    link(&f.library, original, edit).unwrap();
    assert!(f.suggested().is_empty());
    assert_eq!(
        f.versions(remix),
        [
            (original, None, true),
            (edit, Some("Radio Edit".into()), false)
        ]
    );
}

#[test]
fn recordings_stay_apart() {
    let f = fixture();
    let original = f.add("Song", "Band");
    let remix = f.add("Song (Remix)", "Band");
    let (ro, rr) = (f.recording(original), f.recording(remix));
    link(&f.library, remix, original).unwrap();
    assert_eq!((f.recording(original), f.recording(remix)), (ro, rr));
    assert!(
        crate::recordings::recording_songs(&f.library, original)
            .unwrap()
            .is_empty()
    );
    assert!(
        crate::recordings::suggestions(&f.library)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn rejecting_stops_the_suggestion_and_undo_brings_it_back() {
    let f = fixture();
    let original = f.add("Song", "Band");
    let remix = f.add("Song (Remix)", "Band");
    let offered = f.suggested();

    let rejected = unlink(&f.library, original, remix).unwrap();
    assert!(f.suggested().is_empty());
    assert_eq!(
        decision(&f.library, remix, original).unwrap(),
        Some(VersionKind::Unlink)
    );
    undo(&f.library, &rejected).unwrap();
    assert_eq!(decision(&f.library, remix, original).unwrap(), None);
    assert_eq!(f.suggested(), offered);

    let accepted = link(&f.library, remix, original).unwrap();
    assert!(accepted.removed.is_empty());
    undo(&f.library, &accepted).unwrap();
    assert!(f.versions(original).is_empty());
    assert_eq!(f.suggested(), offered);
}

#[test]
fn unlinking_by_hand_removes_the_link_and_undo_puts_it_back() {
    let f = fixture();
    let a = f.add("Song", "Band");
    let a_copy = f.add("Song", "Band");
    crate::recordings::link(&f.library, a, a_copy).unwrap();
    let b = f.add("Unrelated Title", "Other");
    link(&f.library, a_copy, b).unwrap();
    // Linked through a copy of the Recording: still a version of every copy.
    assert_eq!(f.versions(a), [(b, None, true)]);
    let linked_at = decision(&f.library, a_copy, b).unwrap();

    // Unlink on a's page removes the link between the two Recordings.
    let undone = unlink(&f.library, a, b).unwrap();
    assert_eq!(undone.removed.len(), 1);
    assert!(f.versions(a).is_empty() && f.versions(b).is_empty());

    undo(&f.library, &undone).unwrap();
    assert_eq!(decision(&f.library, a_copy, b).unwrap(), linked_at);
    assert_eq!(decision(&f.library, a, b).unwrap(), None);
    assert_eq!(f.versions(b).len(), 2);
}

#[test]
fn copies_of_one_recording_cant_be_versions() {
    let f = fixture();
    let a = f.add("Song", "Band");
    let b = f.add("Song", "Band");
    crate::recordings::link(&f.library, a, b).unwrap();
    assert!(matches!(
        link(&f.library, a, b),
        Err(VersionError::SameRecording)
    ));
    assert!(matches!(
        link(&f.library, a, a),
        Err(VersionError::SameSong)
    ));
    let gone = SongId(Uuid::now_v7());
    assert!(matches!(
        link(&f.library, a, gone),
        Err(VersionError::UnknownSong(_))
    ));
}

#[test]
fn links_follow_a_song_and_go_with_it() {
    let f = fixture();
    let original = f.add("Song", "Band");
    let remix = f.add("Song (Remix)", "Band");
    let replacement = f.add("Song (Remix)", "Band");
    link(&f.library, remix, original).unwrap();

    let tx = f.conn().unchecked_transaction().unwrap();
    move_links(&tx, remix.0.as_bytes(), replacement.0.as_bytes()).unwrap();
    tx.commit().unwrap();
    assert_eq!(
        decision(&f.library, replacement, original).unwrap(),
        Some(VersionKind::Link)
    );
    assert_eq!(decision(&f.library, remix, original).unwrap(), None);

    f.conn()
        .execute("DELETE FROM song WHERE id = ?1", [replacement.0.as_bytes()])
        .unwrap();
    assert!(f.versions(original).is_empty());
}

/// Run with `cargo test -p opentransorma-core --release -- --ignored --nocapture`.
#[test]
#[ignore = "suggests versions among 100k Songs; run by hand to measure"]
fn suggests_versions_among_100k_songs_quickly() {
    const SONGS: usize = 100_000;
    let f = fixture();
    let tx = f.conn().unchecked_transaction().unwrap();
    let mut recording = 0;
    for n in 0..SONGS {
        let id = Uuid::now_v7();
        // Every 20th Song is a remix of the one before it; a few hundred Songs share
        // the same Title ("Intro") across many Artists.
        let title = if n % 20 == 1 {
            format!("Track {} (Remix)", n - 1)
        } else if n % 200 == 7 {
            "Intro".to_owned()
        } else if n % 200 == 8 {
            "Intro (Live)".to_owned()
        } else {
            format!("Track {n}")
        };
        recording += 1;
        tx.execute("INSERT INTO recording (id) VALUES (?1)", [recording])
            .unwrap();
        tx.execute(
            "INSERT INTO song (id, root_folder_id, rel_path, tags_state, first_seen_at,
                               last_seen_at, title, recording_id, duration_ms)
             VALUES (?1, 1, ?2, 'read', 0, 0, ?3, ?4, 200000)",
            params![id.as_bytes(), format!("{n}.flac"), title, recording],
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
    }
    tx.commit().unwrap();

    let started = Instant::now();
    let offered = suggestions(&f.library).unwrap();
    let took = started.elapsed();
    println!("{} version suggestions in {took:?}", offered.len());
    // 5,000 remixes, and each "Intro (Live)" with the "Intro" by the same Artist.
    assert_eq!(offered.len(), SONGS / 20 + SONGS / 200);
    assert!(took.as_secs() < 3, "{took:?}");
}
