use std::path::{Path, PathBuf};
use std::time::Instant;

use rusqlite::{Connection, params};
use uuid::Uuid;

use super::*;
use crate::app_data::AppData;
use crate::library::Opened;
use crate::scan::scan;

struct Fixture {
    dir: tempfile::TempDir,
    music: PathBuf,
    library: Library,
    device: Uuid,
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
        device: Uuid::now_v7(),
        dir,
    }
}

/// Tags for a Song: `TITLE`, `ALBUM`, `ALBUMARTIST`, `DATE`, `ISRC` also fill the
/// `song` columns, as the tag readers do.
type Tags<'a> = &'a [(&'a str, &'a str)];

impl Fixture {
    fn conn(&self) -> &Connection {
        self.library.conn()
    }

    fn scan(&mut self) -> crate::scan::ScanReport {
        scan(&mut self.library, self.device).unwrap()
    }

    fn touch(&self, rel_path: &str, contents: &[u8]) -> PathBuf {
        let path = self.music.join(rel_path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, contents).unwrap();
        path
    }

    fn id(&self, rel_path: &str) -> SongId {
        let bytes: Vec<u8> = self
            .conn()
            .query_row("SELECT id FROM song WHERE rel_path = ?1", [rel_path], |r| {
                r.get(0)
            })
            .unwrap();
        SongId(Uuid::from_slice(&bytes).unwrap())
    }

    /// Adds a Song whose Tags were read, without a file.
    fn add(&self, rel_path: &str, tags: Tags<'_>) -> SongId {
        let id = SongId(Uuid::now_v7());
        self.conn()
            .execute(
                "INSERT INTO song (id, root_folder_id, rel_path, tags_state, first_seen_at,
                                   last_seen_at, duration_ms)
                 VALUES (?1, 1, ?2, 'read', 0, 0, 200000)",
                params![id.0.as_bytes(), rel_path],
            )
            .unwrap();
        self.retag(id, tags);
        id
    }

    /// Replaces a Song's Tags, as reading changed Tags does.
    fn retag(&self, song: SongId, tags: Tags<'_>) {
        let id = song.0.as_bytes().to_vec();
        let get = |field: &str| {
            tags.iter()
                .find(|(f, _)| *f == field)
                .map(|(_, v)| (*v).to_owned())
        };
        let tx = self.conn().unchecked_transaction().unwrap();
        tx.execute("DELETE FROM tag WHERE song_id = ?1", [&id])
            .unwrap();
        for (ord, (field, value)) in tags.iter().enumerate() {
            tx.execute(
                "INSERT INTO tag (song_id, field, ord, value) VALUES (?1, ?2, ?3, ?4)",
                params![id, field, ord as i64, value],
            )
            .unwrap();
        }
        tx.execute(
            "UPDATE song SET tags_state = 'read', title = ?2, album = ?3, album_artist = ?4,
                             year = ?5, isrc = ?6, is_compilation = ?7
             WHERE id = ?1",
            params![
                id,
                get("TITLE"),
                get("ALBUM"),
                get("ALBUMARTIST"),
                get("DATE").and_then(|d| d.parse::<i64>().ok()),
                get("ISRC"),
                get("COMPILATION").is_some()
            ],
        )
        .unwrap();
        crate::facets::derive_songs(&tx, std::slice::from_ref(&id)).unwrap();
        crate::recordings::regroup_songs(&tx, &[id]).unwrap();
        tx.commit().unwrap();
    }

    fn items(&self, kind: ItemKind) -> Vec<Item> {
        items(&self.library, kind, Show::Active, 0, usize::MAX)
            .unwrap()
            .items
    }

    fn dismissed(&self, kind: ItemKind) -> Vec<Item> {
        items(&self.library, kind, Show::Dismissed, 0, usize::MAX)
            .unwrap()
            .items
    }

    fn subjects(&self, kind: ItemKind) -> Vec<String> {
        self.items(kind).into_iter().map(|i| i.subject).collect()
    }

    fn count(&self, kind: ItemKind) -> (usize, usize) {
        let o = overview(&self.library).unwrap();
        let k = o
            .sections
            .iter()
            .flat_map(|s| &s.kinds)
            .find(|k| k.kind == kind)
            .unwrap();
        (k.active, k.dismissed)
    }

    fn status(&self, song: SongId) -> Option<(String, String)> {
        self.conn()
            .query_row(
                "SELECT rel_path, status FROM song WHERE id = ?1",
                [song.0.as_bytes()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok()
    }

    fn playlist(&self, songs: &[SongId]) -> crate::playlists::PlaylistId {
        crate::playlists::create_playlist(&self.library, None, "Mix", songs).unwrap()
    }

    fn entries(&self, playlist: crate::playlists::PlaylistId) -> Vec<(i64, SongId)> {
        self.conn()
            .prepare("SELECT ord, song_id FROM playlist_entry WHERE playlist_id = ?1 ORDER BY ord")
            .unwrap()
            .query_map([playlist.0.as_bytes()], |r| {
                Ok((
                    r.get(0)?,
                    SongId(Uuid::from_slice(&r.get::<_, Vec<u8>>(1)?).unwrap()),
                ))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn play(&self, song: SongId) -> Vec<u8> {
        let id = Uuid::now_v7().as_bytes().to_vec();
        self.conn()
            .execute(
                "INSERT INTO play (id, song_id, started_at, tz_offset_min, played_ms,
                                   duration_ms, device_id, title)
                 VALUES (?1, ?2, 1, 0, 100000, 200000, ?3, 'Played')",
                params![id, song.0.as_bytes(), self.device.as_bytes()],
            )
            .unwrap();
        id
    }

    fn play_song(&self, play: &[u8]) -> Option<SongId> {
        let id: Option<Vec<u8>> = self
            .conn()
            .query_row("SELECT song_id FROM play WHERE id = ?1", [play], |r| {
                r.get(0)
            })
            .unwrap();
        id.map(|b| SongId(Uuid::from_slice(&b).unwrap()))
    }
}

fn set_mtime(path: &Path, ms: u64) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms))
        .unwrap();
}

// ---- New ------------------------------------------------------------------------------

#[test]
fn the_first_scan_marks_nothing_new_and_later_songs_are_new_until_reviewed() {
    let mut f = fixture();
    f.touch("a.mp3", b"a");
    f.scan();
    assert!(f.items(ItemKind::New).is_empty(), "the first scan");

    std::thread::sleep(std::time::Duration::from_millis(20));
    f.touch("b.mp3", b"b");
    f.touch("c.mp3", b"c");
    f.scan();
    let (b, c) = (f.id("b.mp3"), f.id("c.mp3"));
    let mut new = f.subjects(ItemKind::New);
    new.sort();
    let mut expected = vec![b.0.to_string(), c.0.to_string()];
    expected.sort();
    assert_eq!(new, expected);
    assert_eq!(ItemKind::New.section(), Section::New);

    assert_eq!(mark_reviewed(&f.library, &[b]).unwrap(), 1);
    assert_eq!(f.subjects(ItemKind::New), [c.0.to_string()]);
    assert_eq!(mark_all_reviewed(&f.library).unwrap(), 2);
    assert!(f.items(ItemKind::New).is_empty());
}

// ---- Dismissing ------------------------------------------------------------------------

#[test]
fn a_dismissed_item_comes_back_only_when_its_data_changes() {
    let f = fixture();
    let song = f.add("single.mp3", &[("TITLE", "Single"), ("ARTIST", "Solo")]);
    f.add("other.mp3", &[("TITLE", "Other"), ("ARTIST", "Else")]);
    let subject = song.0.to_string();
    assert!(f.subjects(ItemKind::LooseTrack).contains(&subject));

    dismiss(&f.library, ItemKind::LooseTrack, &subject).unwrap();
    assert!(!f.subjects(ItemKind::LooseTrack).contains(&subject));
    assert_eq!(f.count(ItemKind::LooseTrack), (1, 1));
    let dismissed = f.dismissed(ItemKind::LooseTrack);
    assert_eq!(dismissed.len(), 1);
    assert!(dismissed[0].dismissed);

    // Unrelated changes leave it dismissed.
    f.retag(
        f.id("other.mp3"),
        &[("TITLE", "Other 2"), ("ARTIST", "Else")],
    );
    f.add("third.mp3", &[("TITLE", "Third")]);
    assert!(!f.subjects(ItemKind::LooseTrack).contains(&subject));

    // The Song's Tags change (still no Album): back in the Crate.
    f.retag(
        song,
        &[("TITLE", "Single"), ("ARTIST", "Solo"), ("GENRE", "Pop")],
    );
    assert!(f.subjects(ItemKind::LooseTrack).contains(&subject));
    assert!(f.dismissed(ItemKind::LooseTrack).is_empty());

    // Undo a dismissal.
    dismiss(&f.library, ItemKind::LooseTrack, &subject).unwrap();
    assert!(undismiss(&f.library, ItemKind::LooseTrack, &subject).unwrap());
    assert!(f.subjects(ItemKind::LooseTrack).contains(&subject));

    assert!(matches!(
        dismiss(&f.library, ItemKind::LooseTrack, "no such subject"),
        Err(CrateError::NoItem)
    ));
}

#[test]
fn a_dismissed_spelling_variant_comes_back_with_a_new_spelling() {
    let f = fixture();
    f.add("a.mp3", &[("TITLE", "A"), ("GENRE", "Hip Hop")]);
    f.add("b.mp3", &[("TITLE", "B"), ("GENRE", "Hip hop")]);
    let [item] = f.items(ItemKind::SpellingVariant).try_into().unwrap();
    dismiss(&f.library, ItemKind::SpellingVariant, &item.subject).unwrap();
    assert!(f.items(ItemKind::SpellingVariant).is_empty());

    // Another Song with an existing spelling: same data behind the item.
    f.add("c.mp3", &[("TITLE", "C"), ("GENRE", "Hip Hop")]);
    assert!(f.items(ItemKind::SpellingVariant).is_empty());

    f.add("d.mp3", &[("TITLE", "D"), ("GENRE", "HIP HOP")]);
    assert_eq!(f.subjects(ItemKind::SpellingVariant), [item.subject]);
}

// ---- Tag gaps --------------------------------------------------------------------------

#[test]
fn tag_gaps_follow_the_checklist() {
    let f = fixture();
    let bare = f.add(
        "Folder/01 Track.mp3",
        &[("TITLE", "01 Track"), ("ALBUM", "LP")],
    );
    let full = f.add(
        "full.mp3",
        &[
            ("TITLE", "Full"),
            ("ARTIST", "A"),
            ("ALBUMARTIST", "A"),
            ("ALBUM", "LP"),
            ("GENRE", "Pop"),
            ("DATE", "2020"),
        ],
    );
    let loose = f.add("loose.mp3", &[("TITLE", "Loose"), ("ARTIST", "A")]);
    let comp = f.add(
        "comp.mp3",
        &[
            ("TITLE", "Comp"),
            ("ARTIST", "A"),
            ("ALBUM", "Hits"),
            ("COMPILATION", "1"),
            ("GENRE", "Pop"),
            ("DATE", "2001"),
        ],
    );

    let gaps: Vec<(SongId, Vec<String>)> = f
        .items(ItemKind::TagGap)
        .into_iter()
        .map(|i| match i.detail {
            Detail::TagGap { song, fields } => (song, fields),
            other => panic!("{other:?}"),
        })
        .collect();
    let of = |song| {
        gaps.iter()
            .find(|(s, _)| *s == song)
            .map(|(_, g)| g.clone())
            .unwrap_or_default()
    };
    assert_eq!(
        of(bare),
        ["TITLE", "ARTIST", "ALBUMARTIST", "GENRE", "YEAR"]
    );
    assert!(of(full).is_empty());
    assert_eq!(of(loose), ["GENRE", "YEAR"], "no Album, so no Album Artist");
    assert!(
        of(comp).is_empty(),
        "a compilation's Album Artist is Various Artists"
    );

    set_gap_checklist(&f.library, &["style", "Genre", "STYLE"]).unwrap();
    assert_eq!(gap_checklist(&f.library).unwrap(), ["STYLE", "GENRE"]);
    assert_eq!(f.items(ItemKind::TagGap).len(), 4);
    let first = f.items(ItemKind::TagGap).remove(0);
    let Detail::TagGap { fields, .. } = first.detail else {
        panic!()
    };
    assert_eq!(fields[0], "STYLE");
}

#[test]
fn a_song_with_no_album_is_a_loose_track() {
    let f = fixture();
    let loose = f.add("a.mp3", &[("TITLE", "A"), ("ARTIST", "X")]);
    f.add("b.mp3", &[("TITLE", "B"), ("ARTIST", "X"), ("ALBUM", "LP")]);
    // Tags not read yet: nothing to judge.
    f.conn()
        .execute(
            "INSERT INTO song (id, root_folder_id, rel_path, first_seen_at, last_seen_at)
             VALUES (?1, 1, 'pending.mp3', 0, 0)",
            [Uuid::now_v7().as_bytes()],
        )
        .unwrap();
    assert_eq!(f.subjects(ItemKind::LooseTrack), [loose.0.to_string()]);
}

#[test]
fn the_badge_counts_only_what_needs_the_user() {
    let f = fixture();
    let song = f.add("a.mp3", &[("TITLE", "A"), ("ARTIST", "X")]);
    // A Loose track (Tag gaps) alone doesn't raise the badge.
    let o = overview(&f.library).unwrap();
    assert_eq!(f.count(ItemKind::LooseTrack).0, 1);
    assert_eq!(o.badge, 0);

    record_write_failure(&f.library, song, &["GENRE"], "rolled back").unwrap();
    assert_eq!(overview(&f.library).unwrap().badge, 1);
}

#[test]
fn spellings_differing_in_case_accents_whitespace_or_and_are_variants() {
    let f = fixture();
    let a = f.add("a.mp3", &[("TITLE", "1"), ("ARTIST", "Simon & Garfunkel")]);
    let b = f.add(
        "b.mp3",
        &[("TITLE", "2"), ("ARTIST", "Simon and Garfunkel")],
    );
    f.add("c.mp3", &[("TITLE", "3"), ("ARTIST", "Beyoncé")]);
    f.add("d.mp3", &[("TITLE", "4"), ("ARTIST", "BEYONCE")]);
    f.add("e.mp3", &[("TITLE", "5"), ("ARTIST", "AC/DC")]);
    f.add("f.mp3", &[("TITLE", "6"), ("ARTIST", "ACDC")]);
    f.add(
        "g.mp3",
        &[("TITLE", "7"), ("ARTIST", "X"), ("ALBUM", "Blue Lines")],
    );
    f.add(
        "h.mp3",
        &[("TITLE", "8"), ("ARTIST", "X"), ("ALBUM", "Blue  lines")],
    );
    f.add(
        "i.mp3",
        &[("TITLE", "9"), ("ARTIST", "Y"), ("ALBUM", "Blue Lines")],
    );

    let items = f.items(ItemKind::SpellingVariant);
    let found: Vec<(VariantField, Vec<String>)> = items
        .iter()
        .map(|i| match &i.detail {
            Detail::SpellingVariant { field, spellings } => {
                let mut v: Vec<String> = spellings.iter().map(|s| s.value.clone()).collect();
                v.sort();
                (*field, v)
            }
            other => panic!("{other:?}"),
        })
        .collect();
    // The `&` Artist is split into two Artists by default; its Album Artist isn't set.
    assert!(
        found.contains(&(
            VariantField::Artist,
            vec!["BEYONCE".into(), "Beyoncé".into()]
        )),
        "{found:?}"
    );
    assert!(found.contains(&(
        VariantField::Album,
        vec!["Blue  lines".into(), "Blue Lines".into()]
    )));
    assert!(
        !found
            .iter()
            .any(|(_, v)| v.iter().any(|s| s.starts_with("AC"))),
        "punctuation is not ignored"
    );
    assert_eq!(found.len(), 2, "{found:?}");

    // `&`/`and` count as the same, once kept whole.
    never_split(&f.library, Facet::Artist, "Simon & Garfunkel").unwrap();
    let subject = f
        .items(ItemKind::SpellingVariant)
        .into_iter()
        .find(|i| {
            matches!(&i.detail, Detail::SpellingVariant { spellings, .. }
                if spellings.iter().any(|s| s.value == "Simon and Garfunkel"))
        })
        .expect("Simon & Garfunkel and Simon and Garfunkel")
        .subject;
    let mut songs = variant_songs(&f.library, &subject).unwrap();
    songs.sort_by_key(|s| s.0);
    let mut expected = vec![a, b];
    expected.sort_by_key(|s| s.0);
    assert_eq!(songs, expected);
}

#[test]
fn joiners_that_are_not_separators_are_suspicious() {
    let f = fixture();
    let feat = f.add(
        "a.mp3",
        &[
            ("TITLE", "Song feat. Someone"),
            ("ARTIST", "Main Feat. Guest"),
        ],
    );
    let dnb = f.add(
        "b.mp3",
        &[("TITLE", "Tune"), ("ARTIST", "Z"), ("GENRE", "Drum & Bass")],
    );
    // ` & ` is an Artist Separator, so it was split: nothing suspicious.
    f.add("c.mp3", &[("TITLE", "Duet"), ("ARTIST", "A & B")]);

    let found: Vec<(SongId, Facet, String, Vec<String>)> = f
        .items(ItemKind::SuspiciousSeparator)
        .into_iter()
        .map(|i| match i.detail {
            Detail::SuspiciousSeparator {
                song,
                facet,
                value,
                joiners,
                ..
            } => (song, facet, value, joiners),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        found,
        [
            (
                feat,
                Facet::Artist,
                "Main Feat. Guest".to_owned(),
                vec![" Feat. ".to_owned()]
            ),
            (
                dnb,
                Facet::Genre,
                "Drum & Bass".to_owned(),
                vec![" & ".to_owned()]
            ),
        ]
    );

    never_split(&f.library, Facet::Genre, "Drum & Bass").unwrap();
    split_on(&f.library, Facet::Artist, " Feat. ", SplitScope::Library).unwrap();
    assert!(f.items(ItemKind::SuspiciousSeparator).is_empty());
    let artists: Vec<String> = f
        .conn()
        .prepare(
            "SELECT value FROM song_facet WHERE song_id = ?1 AND facet = 'artist' ORDER BY ord",
        )
        .unwrap()
        .query_map([feat.0.as_bytes()], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(artists, ["Main", "Guest"]);
}

#[test]
fn split_on_this_can_apply_to_one_song() {
    let f = fixture();
    let one = f.add("a.mp3", &[("TITLE", "1"), ("ARTIST", "P x Q")]);
    let two = f.add("b.mp3", &[("TITLE", "2"), ("ARTIST", "R x S")]);
    split_on(
        &f.library,
        Facet::Artist,
        " x ",
        SplitScope::Song { song: one },
    )
    .unwrap();
    let flagged: Vec<SongId> = f
        .items(ItemKind::SuspiciousSeparator)
        .into_iter()
        .flat_map(|i| i.detail.songs())
        .collect();
    assert_eq!(flagged, [two]);
    let own = crate::facets::song_separators(&f.library, one, "ARTIST")
        .unwrap()
        .unwrap();
    assert!(own.contains(&" x ".to_owned()) && own.contains(&", ".to_owned()));
}

// ---- Problems and Not read yet ---------------------------------------------------------

#[test]
fn write_failures_are_problems_until_cleared() {
    let f = fixture();
    let song = f.add("a.mp3", &[("TITLE", "A")]);
    let id = record_write_failure(&f.library, song, &["GENRE", "STYLE"], "rolled back").unwrap();
    let [item] = f.items(ItemKind::WriteFailure).try_into().unwrap();
    assert_eq!(item.subject, id.to_string());
    assert_eq!(
        item.detail,
        Detail::WriteFailure {
            id,
            song,
            attempted_at: match item.detail {
                Detail::WriteFailure { attempted_at, .. } => attempted_at,
                _ => unreachable!(),
            },
            fields: vec!["GENRE".into(), "STYLE".into()],
            reason: "rolled back".into(),
        }
    );
    let o = overview(&f.library).unwrap();
    assert_eq!(o.sections[0].section, Section::Problems);
    assert_eq!(o.sections[0].active, 1);

    assert_eq!(clear_write_failures(&f.library, song).unwrap(), 1);
    assert!(f.items(ItemKind::WriteFailure).is_empty());
}

#[test]
fn unimportable_and_unread_cloud_only_files_are_listed() {
    let f = fixture();
    let bad = f.add("bad.mp3", &[]);
    f.conn()
        .execute(
            "UPDATE song SET status = 'unimportable' WHERE id = ?1",
            [bad.0.as_bytes()],
        )
        .unwrap();
    let cloud = SongId(Uuid::now_v7());
    f.conn()
        .execute(
            "INSERT INTO song (id, root_folder_id, rel_path, is_cloud_only, size,
                               first_seen_at, last_seen_at)
             VALUES (?1, 1, 'cloud.flac', 1, 3000000, 0, 0)",
            [cloud.0.as_bytes()],
        )
        .unwrap();

    assert_eq!(f.subjects(ItemKind::Unimportable), [bad.0.to_string()]);
    // Found Unimportable before the reason was kept.
    assert_eq!(
        f.items(ItemKind::Unimportable)[0].detail,
        Detail::Unimportable {
            song: bad,
            cause: None,
            detail: None
        }
    );
    assert_eq!(f.subjects(ItemKind::NotReadYet), [cloud.0.to_string()]);
    assert_eq!(overview(&f.library).unwrap().not_read_yet_bytes, 3_000_000);
    assert_eq!(not_read_yet_songs(&f.library).unwrap(), [cloud]);
}

#[test]
fn unimportable_items_say_why() {
    let f = fixture();
    let bad = f.add("bad.mp3", &[]);
    f.conn()
        .execute(
            "UPDATE song SET status = 'unimportable', unimportable_cause = 'protected',
                             unimportable_detail = 'the file is DRM-protected'
             WHERE id = ?1",
            [bad.0.as_bytes()],
        )
        .unwrap();

    let item = &f.items(ItemKind::Unimportable)[0];

    assert_eq!(
        item.detail,
        Detail::Unimportable {
            song: bad,
            cause: Some(UnimportableCause::Protected),
            detail: Some("the file is DRM-protected".into())
        }
    );
    let json = serde_json::to_value(item).unwrap();
    assert_eq!(json["detail"]["type"], "unimportable");
    assert_eq!(json["detail"]["cause"], "protected");
    assert_eq!(json["detail"]["detail"], "the file is DRM-protected");
}

#[test]
fn download_and_read_all_takes_the_active_not_read_yet_songs() {
    let f = fixture();
    let insert = |rel_path: &str| {
        let id = SongId(Uuid::now_v7());
        f.conn()
            .execute(
                "INSERT INTO song (id, root_folder_id, rel_path, is_cloud_only, size,
                                   first_seen_at, last_seen_at)
                 VALUES (?1, 1, ?2, 1, 1000, 0, 0)",
                params![id.0.as_bytes(), rel_path],
            )
            .unwrap();
        id
    };
    let (a, b) = (insert("a.flac"), insert("b.flac"));
    dismiss(&f.library, ItemKind::NotReadYet, &b.0.to_string()).unwrap();

    assert_eq!(not_read_yet_songs(&f.library).unwrap(), [a]);
}

// ---- Missing Songs ---------------------------------------------------------------------

#[test]
fn removing_a_missing_song_keeps_its_plays_and_closes_up_playlists() {
    let mut f = fixture();
    for name in ["a.mp3", "b.mp3", "c.mp3"] {
        f.touch(name, name.as_bytes());
    }
    f.scan();
    let (a, b, c) = (f.id("a.mp3"), f.id("b.mp3"), f.id("c.mp3"));
    f.retag(b, &[("TITLE", "B"), ("ARTIST", "Only B")]);
    let mix = f.playlist(&[a, b, c]);
    let play = f.play(b);
    std::fs::remove_file(f.music.join("b.mp3")).unwrap();
    f.scan();

    let [item] = f.items(ItemKind::Missing).try_into().unwrap();
    assert_eq!(
        item.detail,
        Detail::Missing {
            song: b,
            last_seen_at: match item.detail {
                Detail::Missing { last_seen_at, .. } => last_seen_at,
                _ => unreachable!(),
            },
            playlists: 1,
            copies: vec![],
        }
    );
    assert!(matches!(
        remove_missing(&f.library, &[a]),
        Err(CrateError::NotMissing)
    ));

    assert_eq!(remove_missing(&f.library, &[b]).unwrap(), 1);
    assert!(f.status(b).is_none());
    assert!(f.items(ItemKind::Missing).is_empty());
    assert_eq!(f.entries(mix), [(0, a), (1, c)]);
    assert_eq!(f.play_song(&play), None, "the Play stays, without its Song");
    let artists: i64 = f
        .conn()
        .query_row(
            "SELECT count(*) FROM artist WHERE name = 'Only B'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(artists, 0, "the Artist went with its only Song");
}

#[test]
fn relinking_to_a_file_already_found_as_a_new_song_keeps_the_old_id() {
    let mut f = fixture();
    f.touch("old.mp3", b"old");
    f.scan();
    let old = f.id("old.mp3");
    f.retag(old, &[("TITLE", "Old"), ("ARTIST", "A")]);
    let mix = f.playlist(&[old]);
    let old_play = f.play(old);
    std::fs::remove_file(f.music.join("old.mp3")).unwrap();
    f.touch("Elsewhere/renamed.mp3", b"something else entirely");
    f.scan();
    let fresh = f.id("Elsewhere/renamed.mp3");
    f.retag(fresh, &[("TITLE", "Renamed"), ("ARTIST", "B")]);
    let other_mix = f.playlist(&[fresh]);
    let fresh_play = f.play(fresh);
    assert_eq!(f.status(old).unwrap().1, "missing");

    relink(
        &f.library,
        old,
        &f.music.join("Elsewhere/renamed.mp3"),
        f.device,
    )
    .unwrap();

    assert_eq!(
        f.status(old).unwrap(),
        ("Elsewhere/renamed.mp3".into(), "present".into())
    );
    assert!(f.status(fresh).is_none(), "folded into the old Song");
    assert_eq!(f.entries(mix), [(0, old)]);
    assert_eq!(f.entries(other_mix), [(0, old)]);
    assert_eq!(f.play_song(&old_play), Some(old));
    assert_eq!(f.play_song(&fresh_play), Some(old));
    let title: String = f
        .conn()
        .query_row(
            "SELECT title FROM song WHERE id = ?1",
            [old.0.as_bytes()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(title, "Renamed", "the file's Tags win");
    assert!(f.items(ItemKind::Missing).is_empty());
    // A rescan agrees.
    f.scan();
    assert_eq!(f.status(old).unwrap().1, "present");
}

#[test]
fn relinking_to_a_file_not_scanned_yet_reads_it_again() {
    let mut f = fixture();
    f.touch("old.mp3", b"old");
    f.scan();
    let old = f.id("old.mp3");
    f.retag(old, &[("TITLE", "Old")]);
    std::fs::remove_file(f.music.join("old.mp3")).unwrap();
    f.scan();
    let path = f.touch("new.flac", b"new");

    assert!(matches!(
        relink(&f.library, old, &f.dir.path().join("outside.mp3"), f.device),
        Err(CrateError::NotInRootFolder(_))
    ));
    let cover = f.touch("cover.jpg", b"jpg");
    assert!(matches!(
        relink(&f.library, old, &cover, f.device),
        Err(CrateError::NotAudio(_))
    ));
    assert!(matches!(
        relink(&f.library, old, &f.music.join("gone.mp3"), f.device),
        Err(CrateError::Io { .. })
    ));

    relink(&f.library, old, &path, f.device).unwrap();
    let state: (String, String, String) = f
        .conn()
        .query_row(
            "SELECT rel_path, status, tags_state FROM song WHERE id = ?1",
            [old.0.as_bytes()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(state, ("new.flac".into(), "present".into(), "stale".into()));
    assert!(matches!(
        relink(&f.library, old, &path, f.device),
        Err(CrateError::NotMissing)
    ));
}

#[test]
fn swapping_in_another_copy_of_the_recording_keeps_playlist_positions() {
    let mut f = fixture();
    for name in ["single.mp3", "album.mp3", "x.mp3"] {
        f.touch(name, name.as_bytes());
    }
    f.scan();
    let (single, album, x) = (f.id("single.mp3"), f.id("album.mp3"), f.id("x.mp3"));
    for song in [single, album] {
        f.retag(
            song,
            &[("TITLE", "Hit"), ("ARTIST", "A"), ("ISRC", "GBAHT2400001")],
        );
    }
    let mix = f.playlist(&[x, single, x]);
    let play = f.play(single);
    std::fs::remove_file(f.music.join("single.mp3")).unwrap();
    f.scan();
    let [item] = f.items(ItemKind::Missing).try_into().unwrap();
    assert!(matches!(item.detail, Detail::Missing { ref copies, .. } if copies == &[album]));

    assert!(matches!(
        swap_in(&f.library, single, x),
        Err(CrateError::NotSameRecording)
    ));
    assert_eq!(swap_in(&f.library, single, album).unwrap(), 1);
    assert_eq!(f.entries(mix), [(0, x), (1, album), (2, x)]);
    assert_eq!(f.play_song(&play), Some(album));
    assert!(f.status(single).is_none());
    assert!(f.items(ItemKind::Missing).is_empty());
}

// ---- Unresolved matches ----------------------------------------------------------------

#[test]
fn picking_the_right_match_settles_the_file_and_the_other_candidates() {
    let mut f = fixture();
    for name in ["a.mp3", "b.mp3"] {
        let path = f.touch(name, b"same");
        set_mtime(&path, 1_700_000_000_000);
    }
    f.scan();
    let (a, b) = (f.id("a.mp3"), f.id("b.mp3"));
    std::fs::remove_file(f.music.join("a.mp3")).unwrap();
    std::fs::remove_file(f.music.join("b.mp3")).unwrap();
    let c = f.touch("c.mp3", b"same");
    set_mtime(&c, 1_700_000_000_000);
    f.conn().execute("DELETE FROM song_file_id", []).unwrap();
    f.scan();

    let [item] = f.items(ItemKind::UnresolvedMatch).try_into().unwrap();
    assert_eq!(item.subject, "c.mp3");
    let Detail::UnresolvedMatch { mut candidates, .. } = item.detail else {
        panic!()
    };
    candidates.sort_by_key(|s| s.0);
    let mut expected = vec![a, b];
    expected.sort_by_key(|s| s.0);
    assert_eq!(candidates, expected);
    let stranger = f.add("z.mp3", &[]);
    assert!(matches!(
        pick_match(&f.library, "c.mp3", stranger, f.device),
        Err(CrateError::NotACandidate)
    ));

    pick_match(&f.library, "c.mp3", b, f.device).unwrap();
    assert_eq!(f.status(b).unwrap(), ("c.mp3".into(), "present".into()));
    assert_eq!(f.status(a).unwrap().1, "missing");
    assert!(f.items(ItemKind::UnresolvedMatch).is_empty());
    f.scan();
    assert_eq!(f.status(b).unwrap(), ("c.mp3".into(), "present".into()));
    assert!(f.items(ItemKind::UnresolvedMatch).is_empty());
}

// ---- Recording-link suggestions --------------------------------------------------------

#[test]
fn accepting_or_rejecting_a_suggestion_settles_it() {
    let f = fixture();
    let a = f.add("a.mp3", &[("TITLE", "Song"), ("ARTIST", "X")]);
    let b = f.add("b.mp3", &[("TITLE", "Song"), ("ARTIST", "X")]);
    let c = f.add("c.mp3", &[("TITLE", "Tune"), ("ARTIST", "Y")]);
    let d = f.add("d.mp3", &[("TITLE", "Tune"), ("ARTIST", "Y")]);
    let pairs: Vec<Vec<SongId>> = f
        .items(ItemKind::RecordingSuggestion)
        .into_iter()
        .map(|i| {
            let mut s = i.detail.songs();
            s.sort_by_key(|s| s.0);
            s
        })
        .collect();
    assert_eq!(pairs.len(), 2);
    assert!(pairs.contains(&vec![a, b]) && pairs.contains(&vec![c, d]));

    let accepted = accept_link(&f.library, a, b).unwrap();
    let rejected = reject_link(&f.library, d, c).unwrap();
    assert!(f.items(ItemKind::RecordingSuggestion).is_empty());
    assert!(
        crate::recordings::recording_songs(&f.library, a)
            .unwrap()
            .contains(&b)
    );

    // Undo brings both suggestions back, and the copies apart again.
    undo_link(&f.library, &accepted).unwrap();
    undo_link(&f.library, &rejected).unwrap();
    assert_eq!(f.items(ItemKind::RecordingSuggestion).len(), 2);
    assert!(
        crate::recordings::recording_songs(&f.library, a)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_suggestion_names_the_albums_both_songs_are_on() {
    let f = fixture();
    let a = f.add(
        "Brat/360.mp3",
        &[
            ("TITLE", "360"),
            ("ARTIST", "Charli xcx"),
            ("ALBUM", "Brat"),
            ("ALBUMARTIST", "Charli xcx"),
        ],
    );
    let b = f.add(
        "Loose/360.mp3",
        &[("TITLE", "360"), ("ARTIST", "Charli xcx")],
    );
    let items = f.items(ItemKind::RecordingSuggestion);
    assert_eq!(items.len(), 1);
    let Detail::RecordingSuggestion {
        song,
        other,
        song_album,
        other_album,
    } = &items[0].detail
    else {
        panic!("not a Recording suggestion: {:?}", items[0].detail);
    };
    let album_of = |id: SongId| if id == *song { song_album } else { other_album };
    assert_eq!(
        album_of(a),
        &Some(crate::now_playing::AlbumRef {
            title: "Brat".into(),
            album_artist: "Charli xcx".into()
        })
    );
    assert_eq!(album_of(b), &None);
    assert!([*song, *other].contains(&a) && [*song, *other].contains(&b));
}

// ---- Version-link suggestions ----------------------------------------------------------

#[test]
fn a_version_suggestion_is_decided_in_needs_a_decision_and_undone() {
    let f = fixture();
    let original = f.add(
        "Brat/360.mp3",
        &[
            ("TITLE", "360"),
            ("ARTIST", "Charli xcx"),
            ("ALBUM", "Brat"),
            ("ALBUMARTIST", "Charli xcx"),
        ],
    );
    let remix = f.add(
        "Remixes/360.mp3",
        &[
            ("TITLE", "360 (A. G. Cook Remix)"),
            ("ARTIST", "Charli xcx"),
        ],
    );
    assert_eq!(
        ItemKind::VersionSuggestion.section(),
        Section::NeedsDecision
    );
    let items = f.items(ItemKind::VersionSuggestion);
    assert_eq!(items.len(), 1);
    let Detail::VersionSuggestion {
        version,
        original: from,
        label,
        version_album,
        original_album,
    } = &items[0].detail
    else {
        panic!("not a version suggestion: {:?}", items[0].detail);
    };
    assert_eq!((*version, *from), (remix, original));
    assert_eq!(label, "A. G. Cook Remix");
    assert_eq!(version_album, &None);
    assert_eq!(original_album.as_ref().unwrap().title, "Brat");
    assert!(f.items(ItemKind::RecordingSuggestion).is_empty());
    let badge = overview(&f.library).unwrap().badge;

    // Dismissing hides it until either Song's Tags change.
    dismiss(&f.library, ItemKind::VersionSuggestion, &items[0].subject).unwrap();
    assert!(f.items(ItemKind::VersionSuggestion).is_empty());
    assert_eq!(overview(&f.library).unwrap().badge, badge - 1);
    undismiss(&f.library, ItemKind::VersionSuggestion, &items[0].subject).unwrap();

    let accepted = accept_version(&f.library, remix, original).unwrap();
    assert!(f.items(ItemKind::VersionSuggestion).is_empty());
    undo_version(&f.library, &accepted).unwrap();
    assert_eq!(f.items(ItemKind::VersionSuggestion).len(), 1);

    let rejected = reject_version(&f.library, remix, original).unwrap();
    assert!(f.items(ItemKind::VersionSuggestion).is_empty());
    undo_version(&f.library, &rejected).unwrap();
    assert_eq!(f.items(ItemKind::VersionSuggestion).len(), 1);
}

// ---- Imported playlist files -----------------------------------------------------------

#[test]
fn a_changed_playlist_file_is_reimported_or_kept() {
    let mut f = fixture();
    for name in ["a.mp3", "b.mp3", "c.mp3"] {
        f.touch(name, name.as_bytes());
    }
    let m3u = f.touch("Mix.m3u8", b"a.mp3\n");
    f.scan();
    let (a, b, c) = (f.id("a.mp3"), f.id("b.mp3"), f.id("c.mp3"));
    let playlist: Vec<u8> = f
        .conn()
        .query_row("SELECT playlist_id FROM playlist_import", [], |r| r.get(0))
        .unwrap();
    let playlist = crate::playlists::PlaylistId(Uuid::from_slice(&playlist).unwrap());
    assert!(f.items(ItemKind::PlaylistChanged).is_empty());

    std::fs::write(&m3u, b"b.mp3\nmissing.mp3\na.mp3\n").unwrap();
    set_mtime(&m3u, 1_800_000_000_000);
    f.scan();
    let [item] = f.items(ItemKind::PlaylistChanged).try_into().unwrap();
    assert_eq!(item.subject, "Mix.m3u8");
    assert!(
        matches!(item.detail, Detail::PlaylistChanged { playlist_name, .. }
        if playlist_name == "Mix")
    );

    let done = reimport_playlist(&f.library, "Mix.m3u8").unwrap();
    assert_eq!(done.entries, 2);
    assert_eq!(done.unresolved.len(), 1);
    assert_eq!(f.entries(playlist), [(0, b), (1, a)]);
    assert!(f.items(ItemKind::PlaylistChanged).is_empty());
    f.scan();
    assert!(f.items(ItemKind::PlaylistChanged).is_empty(), "nothing new");

    // Keep mine: the Playlist stays, and the file isn't flagged until it changes again.
    std::fs::write(&m3u, b"c.mp3\n").unwrap();
    set_mtime(&m3u, 1_900_000_000_000);
    f.scan();
    assert_eq!(f.items(ItemKind::PlaylistChanged).len(), 1);
    keep_my_playlist(&f.library, "Mix.m3u8").unwrap();
    assert!(f.items(ItemKind::PlaylistChanged).is_empty());
    f.scan();
    assert!(f.items(ItemKind::PlaylistChanged).is_empty());
    assert_eq!(f.entries(playlist), [(0, b), (1, a)]);
    let _ = c;
}

#[test]
fn an_unmatched_playlist_entry_is_found_or_removed() {
    let mut f = fixture();
    for name in ["a.mp3", "b.mp3", "c.mp3"] {
        f.touch(name, name.as_bytes());
    }
    f.touch("Mix.m3u8", b"a.mp3\ngone-1.mp3\nb.mp3\ngone-2.mp3\n");
    f.scan();
    let (a, b, c) = (f.id("a.mp3"), f.id("b.mp3"), f.id("c.mp3"));
    let playlist: Vec<u8> = f
        .conn()
        .query_row("SELECT playlist_id FROM playlist_import", [], |r| r.get(0))
        .unwrap();
    let playlist = crate::playlists::PlaylistId(Uuid::from_slice(&playlist).unwrap());
    assert_eq!(f.entries(playlist), [(0, a), (1, b)]);

    let found = f.items(ItemKind::UnmatchedEntry);
    assert_eq!(
        found.iter().map(|i| i.subject.as_str()).collect::<Vec<_>>(),
        ["1:Mix.m3u8", "3:Mix.m3u8"]
    );
    assert!(
        matches!(&found[0].detail, Detail::UnmatchedEntry { playlist_name, entry, ord: 1, .. }
        if playlist_name == "Mix" && entry == "gone-1.mp3")
    );
    assert_eq!(ItemKind::UnmatchedEntry.section(), Section::NeedsDecision);
    // Counted once per Playlist in the badge, however many entries it has.
    let o = overview(&f.library).unwrap();
    assert_eq!(o.badge, 1);
    assert_eq!(f.count(ItemKind::UnmatchedEntry), (2, 0));

    // Find…: the Song goes where the entry stood in the file.
    assert_eq!(
        find_unmatched_entry(&f.library, "1:Mix.m3u8", c).unwrap(),
        1
    );
    assert_eq!(f.entries(playlist), [(0, a), (1, c), (2, b)]);
    assert_eq!(f.subjects(ItemKind::UnmatchedEntry), ["3:Mix.m3u8"]);
    assert!(matches!(
        find_unmatched_entry(&f.library, "1:Mix.m3u8", c),
        Err(CrateError::NoItem)
    ));

    // Remove entry: forgotten; the Playlist is unchanged.
    remove_unmatched_entry(&f.library, "3:Mix.m3u8").unwrap();
    assert!(f.items(ItemKind::UnmatchedEntry).is_empty());
    assert_eq!(f.entries(playlist), [(0, a), (1, c), (2, b)]);

    // Not offered once their Playlist is deleted.
    f.touch("Other.m3u8", b"nowhere.mp3\n");
    f.scan();
    assert_eq!(f.items(ItemKind::UnmatchedEntry).len(), 1);
    f.touch("Third.m3u8", b"one.mp3\ntwo.mp3\n");
    f.scan();
    assert_eq!(f.items(ItemKind::UnmatchedEntry).len(), 3);
    assert_eq!(overview(&f.library).unwrap().badge, 2, "Other and Third");
    let other: Vec<u8> = f
        .conn()
        .query_row(
            "SELECT playlist_id FROM playlist_import WHERE rel_path = 'Other.m3u8'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    crate::playlists::delete_playlist(
        &f.library,
        crate::playlists::PlaylistId(Uuid::from_slice(&other).unwrap()),
    )
    .unwrap();
    assert_eq!(
        f.items(ItemKind::UnmatchedEntry).len(),
        2,
        "only Third's are left"
    );
}

// ---- Added by hand ---------------------------------------------------------------------

fn note_of(item: &Item) -> (SongId, String) {
    match &item.detail {
        Detail::ByHand { song, note, .. } => (*song, note.clone()),
        other => panic!("not added by hand: {other:?}"),
    }
}

#[test]
fn songs_added_by_hand_stay_with_their_note_until_done() {
    let f = fixture();
    let a = f.add("a.mp3", &[("TITLE", "A"), ("ALBUM", "X")]);
    let b = f.add("b.mp3", &[("TITLE", "B"), ("ALBUM", "X")]);
    assert_eq!(
        add_by_hand(&f.library, &[a, b, a], "  wrong year ").unwrap(),
        2
    );
    let notes: Vec<_> = f.items(ItemKind::ByHand).iter().map(note_of).collect();
    assert_eq!(notes.len(), 2);
    assert!(notes.iter().all(|(_, n)| n == "wrong year"));
    assert_eq!(ItemKind::ByHand.section(), Section::NeedsDecision);
    assert_eq!(overview(&f.library).unwrap().badge, 2);

    // Edit note; adding again without a note keeps it, with one replaces it.
    set_note(&f.library, a, "find a better rip").unwrap();
    add_by_hand(&f.library, &[a], "").unwrap();
    let find = |song| {
        f.items(ItemKind::ByHand)
            .iter()
            .map(note_of)
            .find(|(s, _)| *s == song)
            .unwrap()
            .1
    };
    assert_eq!(find(a), "find a better rip");
    add_by_hand(&f.library, &[b], "lyrics").unwrap();
    assert_eq!(find(b), "lyrics");

    // Dismissed, it comes back when added again.
    dismiss(&f.library, ItemKind::ByHand, &b.0.to_string()).unwrap();
    assert_eq!(f.subjects(ItemKind::ByHand), [a.0.to_string()]);
    add_by_hand(&f.library, &[b], "").unwrap();
    assert_eq!(f.items(ItemKind::ByHand).len(), 2);

    // Done.
    assert_eq!(done_by_hand(&f.library, &[a, b]).unwrap(), 2);
    assert!(f.items(ItemKind::ByHand).is_empty());
    assert!(matches!(
        set_note(&f.library, a, "x"),
        Err(CrateError::NoItem)
    ));
    assert!(matches!(
        add_by_hand(&f.library, &[SongId(Uuid::now_v7())], ""),
        Err(CrateError::UnknownSong(_))
    ));
}

#[test]
fn a_note_added_by_hand_follows_relink_and_swap_in_like_plays() {
    let mut f = fixture();
    for name in ["single.mp3", "album.mp3", "old.mp3"] {
        f.touch(name, name.as_bytes());
    }
    f.scan();
    let (single, album, old) = (f.id("single.mp3"), f.id("album.mp3"), f.id("old.mp3"));
    for song in [single, album] {
        f.retag(
            song,
            &[("TITLE", "Hit"), ("ARTIST", "A"), ("ISRC", "GBAHT2400001")],
        );
    }
    add_by_hand(&f.library, &[single], "wrong year").unwrap();
    add_by_hand(&f.library, &[album], "check the cover").unwrap();
    add_by_hand(&f.library, &[old], "").unwrap();
    std::fs::remove_file(f.music.join("single.mp3")).unwrap();
    std::fs::remove_file(f.music.join("old.mp3")).unwrap();
    f.touch("Elsewhere/renamed.mp3", b"something else entirely");
    f.scan();
    let fresh = f.id("Elsewhere/renamed.mp3");
    add_by_hand(&f.library, &[fresh], "new rip").unwrap();

    // Swap in: the note joins the copy's.
    swap_in(&f.library, single, album).unwrap();
    // Relink onto a file already found as a new Song: the old Song keeps the note.
    relink(
        &f.library,
        old,
        &f.music.join("Elsewhere/renamed.mp3"),
        f.device,
    )
    .unwrap();
    let mut notes: Vec<_> = f.items(ItemKind::ByHand).iter().map(note_of).collect();
    notes.sort_by_key(|(s, _)| *s != album);
    assert_eq!(
        notes,
        [
            (album, "check the cover · wrong year".to_owned()),
            (old, "new rip".to_owned())
        ]
    );

    // Removing a Song removes its item.
    std::fs::remove_file(f.music.join("Elsewhere/renamed.mp3")).unwrap();
    f.scan();
    remove_missing(&f.library, &[old]).unwrap();
    assert_eq!(f.subjects(ItemKind::ByHand), [album.0.to_string()]);
}

// ---- Paging and read-only --------------------------------------------------------------

#[test]
fn items_come_a_page_at_a_time_with_their_songs() {
    let f = fixture();
    for i in 0..25 {
        f.add(&format!("{i:02}.mp3"), &[("TITLE", "T"), ("ARTIST", "A")]);
    }
    let page = items(&f.library, ItemKind::LooseTrack, Show::Active, 10, 10).unwrap();
    assert_eq!((page.total, page.offset, page.items.len()), (25, 10, 10));
    assert_eq!(page.songs.len(), 10);
    assert_eq!(page.songs[0].rel_path, "10.mp3");
    let last = items(&f.library, ItemKind::LooseTrack, Show::Active, 20, 10).unwrap();
    assert_eq!(last.items.len(), 5);
}

#[test]
fn a_read_only_library_shows_the_crate_but_refuses_every_change() {
    let mut f = fixture();
    f.touch("a.mp3", b"a");
    f.touch("Mix.m3u8", b"a.mp3\n");
    f.scan();
    let a = f.id("a.mp3");
    f.retag(a, &[("TITLE", "A")]);
    f.library.publish().unwrap();
    let other = AppData::at(f.dir.path().join("other")).with_device_name("Other");
    let Opened::LeaseHeld(held) = Library::open_folder(&other, &f.music).unwrap() else {
        panic!("the first device holds the lease");
    };
    let ro = held.open_read_only().unwrap();

    let o = overview(&ro).unwrap();
    assert!(o.sections.iter().map(|s| s.active).sum::<usize>() > 0);
    let subject = a.0.to_string();
    let refused = |r: Result<(), CrateError>| {
        assert!(
            matches!(r, Err(CrateError::Library(LibraryError::ReadOnly))),
            "{r:?}"
        );
    };
    refused(dismiss(&ro, ItemKind::LooseTrack, &subject));
    refused(undismiss(&ro, ItemKind::LooseTrack, &subject).map(drop));
    refused(mark_reviewed(&ro, &[a]).map(drop));
    refused(mark_all_reviewed(&ro).map(drop));
    refused(record_write_failure(&ro, a, &["TITLE"], "x").map(drop));
    refused(clear_write_failures(&ro, a).map(drop));
    refused(relink(&ro, a, &f.music.join("a.mp3"), f.device));
    refused(swap_in(&ro, a, a).map(drop));
    refused(remove_missing(&ro, &[a]).map(drop));
    refused(pick_match(&ro, "a.mp3", a, f.device));
    refused(accept_link(&ro, a, a).map(drop));
    refused(reject_link(&ro, a, a).map(drop));
    let undo = crate::recordings::LinkUndo {
        song: a,
        other: a,
        removed: Vec::new(),
    };
    refused(undo_link(&ro, &undo));
    refused(accept_version(&ro, a, a).map(drop));
    refused(reject_version(&ro, a, a).map(drop));
    let undo = crate::versions::VersionUndo {
        song: a,
        other: a,
        removed: Vec::new(),
    };
    refused(undo_version(&ro, &undo));
    refused(reimport_playlist(&ro, "Mix.m3u8").map(drop));
    refused(keep_my_playlist(&ro, "Mix.m3u8"));
    refused(find_unmatched_entry(&ro, "0:Mix.m3u8", a).map(drop));
    refused(remove_unmatched_entry(&ro, "0:Mix.m3u8"));
    refused(add_by_hand(&ro, &[a], "note").map(drop));
    refused(set_note(&ro, a, "note"));
    refused(done_by_hand(&ro, &[a]).map(drop));
    refused(set_gap_checklist(&ro, &["STYLE"]));
    refused(split_on(&ro, Facet::Artist, " x ", SplitScope::Library));
    refused(never_split(&ro, Facet::Artist, "A, B"));
}

// ---- Timing ----------------------------------------------------------------------------

/// Run with `cargo test -p opentransorma-core --release -- --ignored --nocapture`.
#[test]
#[ignore = "builds a 100k-Song Library; run by hand to measure"]
fn the_crate_answers_quickly_for_100k_songs() {
    const SONGS: usize = 100_000;
    let f = fixture();
    let started = Instant::now();
    {
        let tx = f.conn().unchecked_transaction().unwrap();
        let mut song = tx
            .prepare(
                "INSERT INTO song (id, root_folder_id, rel_path, status, tags_state, is_cloud_only,
                                   size, first_seen_at, last_seen_at, title, album, year,
                                   duration_ms)
                 VALUES (?1, 1, ?2, ?3, ?4, ?5, 5000000, ?6, ?6, ?7, ?8, ?9, 200000)",
            )
            .unwrap();
        let mut tag = tx
            .prepare("INSERT INTO tag (song_id, field, ord, value) VALUES (?1, ?2, 0, ?3)")
            .unwrap();
        for i in 0..SONGS {
            let id = Uuid::now_v7();
            let status = match i % 500 {
                0 => "missing",
                1 => "unimportable",
                _ => "present",
            };
            let cloud = i % 200 == 2;
            let tags_state = if cloud { "pending" } else { "read" };
            let title = if i % 50 == 3 {
                format!("{i:06}")
            } else {
                format!("Song {}", i % 20_000)
            };
            let album = (i % 7 != 0).then(|| format!("Album {}", i / 12));
            let artist = match i % 100 {
                4 => format!("Artist {} feat. Guest", i % 3000),
                5 => format!("ARTIST {}", (i + 1) % 3000),
                _ => format!("Artist {}", i % 3000),
            };
            song.execute(params![
                id.as_bytes(),
                format!("Artist {}/Album {}/{i:06}.mp3", i % 3000, i / 12),
                status,
                tags_state,
                cloud,
                if i < SONGS / 2 { 0 } else { 1 + i as i64 },
                title,
                album,
                (i % 9 != 0).then_some(2000 + (i % 25) as i64),
            ])
            .unwrap();
            if cloud {
                continue;
            }
            tag.execute(params![id.as_bytes(), "TITLE", title]).unwrap();
            tag.execute(params![id.as_bytes(), "ARTIST", artist])
                .unwrap();
            if i % 3 != 0 {
                tag.execute(params![id.as_bytes(), "GENRE", format!("Genre {}", i % 40)])
                    .unwrap();
            }
            if let Some(album) = album {
                tag.execute(params![id.as_bytes(), "ALBUM", album]).unwrap();
                tag.execute(params![
                    id.as_bytes(),
                    "ALBUMARTIST",
                    format!("Artist {}", i % 3000)
                ])
                .unwrap();
            }
        }
        drop((song, tag));
        crate::facets::rederive_all_in(&tx).unwrap();
        crate::recordings::regroup_all_in(&tx).unwrap();
        note_first_scan(&tx, 0).unwrap();
        tx.commit().unwrap();
    }
    println!("built {SONGS} Songs in {:?}", started.elapsed());

    let started = Instant::now();
    let o = overview(&f.library).unwrap();
    let counted = started.elapsed();
    println!("overview in {counted:?}: badge {}", o.badge);
    for s in &o.sections {
        println!("  {:?}: {}", s.section, s.active);
    }
    let mut slowest = std::time::Duration::ZERO;
    for kind in ItemKind::ALL {
        let started = Instant::now();
        let page = items(&f.library, kind, Show::Active, 0, 100).unwrap();
        let took = started.elapsed();
        slowest = slowest.max(took);
        println!("  {kind:?}: {} items, first page in {took:?}", page.total);
    }
    assert!(o.sections.iter().map(|s| s.active).sum::<usize>() > 0);
    assert!(counted.as_secs() < 10, "overview took {counted:?}");
    assert!(slowest.as_secs() < 5, "a page took {slowest:?}");
}
