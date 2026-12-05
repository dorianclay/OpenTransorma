//! The tag editor against real (generated) files in a real Library: every rule of
//! docs/spec/tag-editing.md that the core decides has a test here.

use std::path::{Path, PathBuf};

use lofty::TextEncoding;
use lofty::config::WriteOptions;
use lofty::id3::v2::{
    ExtendedTextFrame, Frame, FrameId, Id3v2Tag, TextInformationFrame, UnsynchronizedTextFrame,
};
use lofty::prelude::*;
use rusqlite::OptionalExtension;
use uuid::Uuid;

use super::*;
use crate::app_data::AppData;
use crate::housekeeping::{ItemKind, Show};
use crate::library::Opened;
use crate::scan::{read_tags, refresh, scan};
use crate::tags::tests::{flac_with_serato, mp3_with_serato, tone};
use crate::tags::write::{FieldEdit, write_tags};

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

/// An mp3 with these ID3v2 text frames (`TXXX:NAME` for user text), in ID3v2.4, or
/// ID3v2.3 if `v23`.
fn mp3(dir: &Path, name: &str, frames: &[(&str, &str)], v23: bool) -> PathBuf {
    let path = tone("tone.mp3", dir, name);
    if frames.is_empty() {
        return path;
    }
    let mut tag = Id3v2Tag::new();
    for (id, text) in frames {
        let frame = match id.strip_prefix("TXXX:") {
            Some(description) => Frame::UserText(ExtendedTextFrame::new(
                TextEncoding::UTF8,
                description.to_owned(),
                (*text).to_owned(),
            )),
            None if *id == "USLT" => Frame::UnsynchronizedText(UnsynchronizedTextFrame::new(
                TextEncoding::UTF8,
                *b"eng",
                String::new(),
                (*text).to_owned(),
            )),
            None => Frame::Text(TextInformationFrame::new(
                FrameId::new((*id).to_owned()).unwrap(),
                TextEncoding::UTF8,
                (*text).to_owned(),
            )),
        };
        tag.insert(frame);
    }
    tag.save_to_path(&path, WriteOptions::default().use_id3v23(v23))
        .unwrap();
    path
}

impl Fixture {
    /// Scans and reads every file's Tags, as opening the Library does.
    fn scan(&mut self) {
        scan(&mut self.library, self.device).unwrap();
        read_tags(&self.library, |_| {}).unwrap();
    }

    fn id(&self, rel_path: &str) -> SongId {
        let bytes: Vec<u8> = self
            .library
            .conn()
            .query_row("SELECT id FROM song WHERE rel_path = ?1", [rel_path], |r| {
                r.get(0)
            })
            .unwrap();
        SongId(Uuid::from_slice(&bytes).unwrap())
    }

    fn save(&self, songs: &[SongId], changes: Vec<FieldChange>) -> (SaveSummary, UndoEdit) {
        self.request(EditRequest {
            songs: songs.to_vec(),
            changes,
            ..EditRequest::default()
        })
    }

    fn request(&self, request: EditRequest) -> (SaveSummary, UndoEdit) {
        plan_edit(&self.library, request)
            .unwrap()
            .run(&self.library)
            .unwrap()
    }

    /// The file's values of `field`, read now.
    fn file(&self, rel_path: &str, field: &str) -> Vec<String> {
        crate::tags::read_file(&self.music.join(rel_path))
            .unwrap()
            .get(field)
            .map(str::to_owned)
            .collect()
    }

    /// The tag cache's values of `field`.
    fn cached(&self, song: SongId, field: &str) -> Vec<String> {
        self.library
            .conn()
            .prepare("SELECT value FROM tag WHERE song_id = ?1 AND field = ?2 ORDER BY ord")
            .unwrap()
            .query_map(rusqlite::params![song.0.as_bytes(), field], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn facet(&self, song: SongId, facet: &str) -> Vec<String> {
        self.library
            .conn()
            .prepare("SELECT value FROM song_facet WHERE song_id = ?1 AND facet = ?2 ORDER BY ord")
            .unwrap()
            .query_map(rusqlite::params![song.0.as_bytes(), facet], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn column(&self, song: SongId, column: &str) -> Option<String> {
        self.library
            .conn()
            .query_row(
                &format!("SELECT CAST({column} AS TEXT) FROM song WHERE id = ?1"),
                [song.0.as_bytes()],
                |r| r.get(0),
            )
            .optional()
            .unwrap()
            .flatten()
    }

    fn field<'v>(&self, view: &'v EditorView, field: &str) -> &'v EditorField {
        view.fields.iter().find(|f| f.field == field).unwrap()
    }
}

fn set(field: &str, values: &[&str]) -> FieldChange {
    FieldChange::Set {
        field: field.into(),
        values: values.iter().map(|v| (*v).to_owned()).collect(),
        shown: None,
    }
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| (*v).to_owned()).collect()
}

// ---------------------------------------------------------------------------------------
// After a write: the cache and everything derived from it

#[test]
fn a_save_updates_the_cache_facets_albums_search_and_recordings_at_once() {
    let mut f = fixture();
    mp3(
        &f.music,
        "a.mp3",
        &[
            ("TIT2", "Old Title"),
            ("TPE1", "Old Artist"),
            ("TALB", "Old Album"),
        ],
        false,
    );
    f.scan();
    let song = f.id("a.mp3");
    let old_album = f.column(song, "album_key");

    let (summary, _) = f.save(
        &[song],
        vec![
            set("TITLE", &["Nouvelle Journée"]),
            set("ARTIST", &["New Artist"]),
            set("ALBUM", &["New Album"]),
            set("ISRC", &["GBAHT2400001"]),
        ],
    );

    assert_eq!(summary.saved, 1, "{summary:?}");
    assert_eq!(f.file("a.mp3", "TITLE"), ["Nouvelle Journée"]);
    assert_eq!(f.cached(song, "TITLE"), ["Nouvelle Journée"]);
    assert_eq!(f.column(song, "title").as_deref(), Some("Nouvelle Journée"));
    assert_eq!(f.facet(song, "artist"), ["New Artist"]);
    assert_ne!(f.column(song, "album_key"), old_album);
    assert!(f.column(song, "album_key").unwrap().ends_with("new album"));
    let found = crate::search::search(&f.library, "journee", 10).unwrap();
    assert_eq!(found.songs, [song]);
    assert!(
        crate::search::search(&f.library, "old title", 10)
            .unwrap()
            .songs
            .is_empty()
    );
    // Grouped into a Recording by its new ISRC.
    assert!(f.column(song, "recording_id").is_some());
    // The file's new size and time are recorded: the watcher finds nothing to read.
    let report = refresh(&f.library, f.device, &[f.music.join("a.mp3")]).unwrap();
    assert_eq!(report.to_read, 0);
    assert_eq!(f.column(song, "tags_state").as_deref(), Some("read"));
}

#[test]
fn a_save_marks_the_song_reviewed() {
    let mut f = fixture();
    f.scan();
    // Songs found after the first scan are New.
    mp3(&f.music, "a.mp3", &[("TIT2", "A")], false);
    f.scan();
    let song = f.id("a.mp3");
    assert!(f.column(song, "reviewed_at").is_none());

    f.save(&[song], vec![set("TITLE", &["B"])]);

    assert!(f.column(song, "reviewed_at").is_some());
}

// ---------------------------------------------------------------------------------------
// What the editor shows

#[test]
fn dj_data_technical_fields_lyrics_and_replaygain_are_never_shown_or_edited() {
    let mut f = fixture();
    mp3_with_serato(&f.music, "serato.mp3");
    mp3(
        &f.music,
        "tech.mp3",
        &[
            ("TIT2", "T"),
            ("TSSE", "LAME 3.100"),
            ("USLT", "la la la"),
            ("TXXX:iTunNORM", "00000001"),
            ("TXXX:REPLAYGAIN_TRACK_GAIN", "-6.5 dB"),
            ("TXXX:SERATO_ANALYSIS", "x"),
            ("TXXX:CATALOGNUMBER", "CAT-001"),
        ],
        false,
    );
    f.scan();
    let songs = [f.id("serato.mp3"), f.id("tech.mp3")];

    let view = editor_view(&f.library, &songs).unwrap();

    let names: Vec<&str> = view.fields.iter().map(|f| f.field.as_str()).collect();
    for hidden in [
        "ENCODER",
        "ENCODERSETTINGS",
        "LYRICS",
        "UNSYNCEDLYRICS",
        "ITUNNORM",
        "REPLAYGAIN_TRACK_GAIN",
    ] {
        assert!(!names.contains(&hidden), "{hidden} is shown: {names:?}");
    }
    assert!(
        !names
            .iter()
            .any(|n| n.to_ascii_uppercase().starts_with("SERATO")),
        "{names:?}"
    );
    assert!(names.contains(&"CATALOGNUMBER"), "{names:?}");
    for refused in [
        "ENCODER",
        "SERATO_MARKERS_V2",
        "LYRICS",
        "REPLAYGAIN_TRACK_GAIN",
    ] {
        assert!(matches!(
            plan_edit(
                &f.library,
                EditRequest {
                    songs: songs.to_vec(),
                    changes: vec![set(refused, &["x"])],
                    ..EditRequest::default()
                }
            ),
            Err(EditorError::NotEditable(_))
        ));
    }
}

#[test]
fn a_selection_shows_keep_where_values_differ_and_chips_for_multi_value_fields() {
    let mut f = fixture();
    mp3(
        &f.music,
        "a.mp3",
        &[
            ("TIT2", "One"),
            ("TPE1", "Charli xcx, Billie Eilish"),
            ("TALB", "Brat"),
        ],
        false,
    );
    mp3(
        &f.music,
        "b.mp3",
        &[("TIT2", "Two"), ("TPE1", "Charli xcx"), ("TALB", "Brat")],
        false,
    );
    f.scan();
    let (a, b) = (f.id("a.mp3"), f.id("b.mp3"));

    let view = editor_view(&f.library, &[a, b]).unwrap();
    assert_eq!(f.field(&view, "TITLE").values, None);
    assert_eq!(f.field(&view, "ALBUM").values, Some(strings(&["Brat"])));
    assert_eq!(f.field(&view, "ALBUM").raw, Some(strings(&["Brat"])));
    let artist = f.field(&view, "ARTIST");
    assert!(artist.multi);
    assert_eq!(artist.values, None);
    assert_eq!(artist.all_values, ["Charli xcx", "Billie Eilish"]);
    // Every common field is offered, even empty ones.
    assert_eq!(f.field(&view, "COMPOSER").values, Some(Vec::new()));
    assert!(view.separators.is_empty());

    let one = editor_view(&f.library, &[a]).unwrap();
    assert_eq!(
        f.field(&one, "ARTIST").values,
        Some(strings(&["Charli xcx", "Billie Eilish"]))
    );
    assert_eq!(
        f.field(&one, "ARTIST").raw,
        Some(strings(&["Charli xcx, Billie Eilish"]))
    );
    let artist = one.separators.iter().find(|s| s.field == "ARTIST").unwrap();
    assert_eq!(artist.library[0], ", ");
    assert_eq!(artist.song, None);
}

#[test]
fn a_multi_song_save_writes_only_the_fields_the_user_changed() {
    let mut f = fixture();
    mp3(
        &f.music,
        "a.mp3",
        &[("TIT2", "One"), ("TALB", "Old")],
        false,
    );
    mp3(
        &f.music,
        "b.mp3",
        &[("TIT2", "Two"), ("TALB", "Old")],
        false,
    );
    f.scan();
    let (a, b) = (f.id("a.mp3"), f.id("b.mp3"));

    let (summary, _) = f.save(&[a, b], vec![set("ALBUM", &["New"])]);

    assert_eq!(summary.saved, 2);
    assert_eq!(f.file("a.mp3", "TITLE"), ["One"]);
    assert_eq!(f.file("b.mp3", "TITLE"), ["Two"]);
    assert_eq!(f.file("a.mp3", "ALBUM"), ["New"]);
    assert_eq!(f.file("b.mp3", "ALBUM"), ["New"]);
    assert_eq!(f.column(a, "album_key"), f.column(b, "album_key"));
}

// ---------------------------------------------------------------------------------------
// Multi-value fields

#[test]
fn add_and_remove_a_value_for_all_keeps_each_files_style() {
    let mut f = fixture();
    // Joined with the Library's Separator, native, and none.
    mp3(&f.music, "joined.mp3", &[("TPE1", "A, B")], false);
    flac_with_serato(&f.music, "native.flac"); // ARTIST One, Two (native)
    mp3(&f.music, "empty.mp3", &[("TIT2", "No Artist")], false);
    f.scan();
    let songs = [f.id("joined.mp3"), f.id("native.flac"), f.id("empty.mp3")];

    let (summary, _) = f.save(
        &songs,
        vec![
            FieldChange::Add {
                field: "ARTIST".into(),
                value: "C".into(),
            },
            FieldChange::Add {
                field: "ARTIST".into(),
                value: "D".into(),
            },
        ],
    );
    assert_eq!(summary.saved, 3, "{summary:?}");
    assert_eq!(f.file("joined.mp3", "ARTIST"), ["A, B, C, D"]);
    assert_eq!(f.file("native.flac", "ARTIST"), ["One", "Two", "C", "D"]);
    // A field that had no value: one string, joined with the Library's Separator.
    assert_eq!(f.file("empty.mp3", "ARTIST"), ["C, D"]);
    assert_eq!(f.facet(songs[2], "artist"), ["C", "D"]);

    let (summary, _) = f.save(
        &songs,
        vec![FieldChange::Remove {
            field: "ARTIST".into(),
            value: "c".into(),
        }],
    );
    assert_eq!(summary.saved, 3);
    assert_eq!(f.file("joined.mp3", "ARTIST"), ["A, B, D"]);
    assert_eq!(f.file("native.flac", "ARTIST"), ["One", "Two", "D"]);
    assert_eq!(f.file("empty.mp3", "ARTIST"), ["D"]);

    // Adding a value a Song already has (folded) changes nothing.
    let (summary, _) = f.save(
        &songs[..1],
        vec![FieldChange::Add {
            field: "ARTIST".into(),
            value: "a".into(),
        }],
    );
    assert_eq!((summary.saved, summary.unchanged), (0, 1));
}

#[test]
fn a_value_joined_with_the_songs_own_separator_is_joined_with_it_again() {
    let mut f = fixture();
    mp3(&f.music, "a.mp3", &[("TCON", "House + Techno")], false);
    mp3(&f.music, "b.mp3", &[("TCON", "House / Techno")], false);
    f.scan();
    let (a, b) = (f.id("a.mp3"), f.id("b.mp3"));
    facets::set_song_separators(&f.library, a, "GENRE", Some(&[" + "])).unwrap();

    let view = editor_view(&f.library, &[a]).unwrap();
    assert_eq!(
        f.field(&view, "GENRE").values,
        Some(strings(&["House", "Techno"]))
    );
    let (summary, _) = f.save(&[a, b], vec![set("GENRE", &["House", "Techno", "Electro"])]);

    assert_eq!(summary.saved, 2, "{summary:?}");
    assert_eq!(f.file("a.mp3", "GENRE"), ["House + Techno + Electro"]);
    assert_eq!(f.file("b.mp3", "GENRE"), ["House / Techno / Electro"]);
    assert_eq!(f.facet(a, "genre"), ["House", "Techno", "Electro"]);
}

#[test]
fn split_exceptions_stay_whole_as_chips() {
    let mut f = fixture();
    mp3(
        &f.music,
        "a.mp3",
        &[("TPE1", "Tyler, The Creator, Kali Uchis")],
        false,
    );
    f.scan();
    let a = f.id("a.mp3");
    facets::add_split_exception(&f.library, "ARTIST", "Tyler, The Creator").unwrap();

    let view = editor_view(&f.library, &[a]).unwrap();
    assert_eq!(
        f.field(&view, "ARTIST").values,
        Some(strings(&["Tyler, The Creator", "Kali Uchis"]))
    );
    f.save(
        &[a],
        vec![FieldChange::Remove {
            field: "ARTIST".into(),
            value: "Kali Uchis".into(),
        }],
    );
    assert_eq!(f.file("a.mp3", "ARTIST"), ["Tyler, The Creator"]);
    assert_eq!(f.facet(a, "artist"), ["Tyler, The Creator"]);
}

// ---------------------------------------------------------------------------------------
// Field names, sort fields and custom fields

#[test]
fn sort_fields_and_mood_in_id3v23_are_written_as_named_frames_not_txxx() {
    let mut f = fixture();
    mp3(&f.music, "v23.mp3", &[("TIT2", "Song")], true);
    f.scan();
    let song = f.id("v23.mp3");
    assert_eq!(f.column(song, "id3_version").as_deref(), Some("ID3v2.3"));

    let (summary, _) = f.save(
        &[song],
        vec![
            set("ARTISTSORT", &["Artist, The"]),
            set("ALBUMSORT", &["Album, The"]),
            set("TITLESORT", &["Song, The"]),
            set("MOOD", &["Dark"]),
        ],
    );

    assert_eq!(summary.saved, 1, "{summary:?}");
    let bytes = std::fs::read(f.music.join("v23.mp3")).unwrap();
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    for frame in [b"TSOP", b"TSOA", b"TSOT", b"TMOO"] {
        assert!(has(frame), "{} missing", String::from_utf8_lossy(frame));
    }
    assert!(!has(b"TXXX"), "written as TXXX");
    assert_eq!(f.file("v23.mp3", "MOOD"), ["Dark"]);
    assert_eq!(f.cached(song, "ARTISTSORT"), ["Artist, The"]);
    assert_eq!(f.column(song, "id3_version").as_deref(), Some("ID3v2.3"));
}

#[test]
fn common_fields_are_written_under_the_name_the_file_uses() {
    let mut f = fixture();
    mp3(&f.music, "a.mp3", &[("TIT2", "A")], false);
    mp3(&f.music, "b.mp3", &[("TIT2", "B"), ("TBPM", "120")], false);
    f.scan();
    let (a, b) = (f.id("a.mp3"), f.id("b.mp3"));
    let view = editor_view(&f.library, &[b]).unwrap();
    assert_eq!(f.field(&view, "BPM").values, Some(strings(&["120"])));

    let (summary, _) = f.save(
        &[a, b],
        vec![
            set("BPM", &["128"]),
            set("INITIALKEY", &["8A"]),
            set("PUBLISHER", &["Label"]),
            set("GROUPING", &["Peak"]),
            set("COMPOSER", &["Someone"]),
            set("COMMENT", &["Nice"]),
            set("DATE", &["2024-06-07"]),
            set("TRACKNUMBER", &["3"]),
            set("TRACKTOTAL", &["12"]),
            set("DISCNUMBER", &["1"]),
            set("DISCTOTAL", &["2"]),
            set("COMPILATION", &["1"]),
        ],
    );

    assert_eq!(summary.saved, 2, "{summary:?}");
    let view = editor_view(&f.library, &[a, b]).unwrap();
    for (field, value) in [
        ("BPM", "128"),
        ("INITIALKEY", "8A"),
        ("PUBLISHER", "Label"),
        ("GROUPING", "Peak"),
        ("COMPOSER", "Someone"),
        ("COMMENT", "Nice"),
        ("DATE", "2024-06-07"),
        ("TRACKNUMBER", "3"),
        ("TRACKTOTAL", "12"),
        ("DISCTOTAL", "2"),
        ("COMPILATION", "1"),
    ] {
        assert_eq!(
            f.field(&view, field).values,
            Some(strings(&[value])),
            "{field}"
        );
    }
    // An ID3 BPM is the TBPM frame, never a TXXX.
    let bytes = std::fs::read(f.music.join("a.mp3")).unwrap();
    let txxx: Vec<String> = bytes
        .windows(4)
        .enumerate()
        .filter(|(_, w)| *w == b"TXXX")
        .map(|(i, _)| String::from_utf8_lossy(&bytes[i + 11..i + 30]).into_owned())
        .collect();
    assert!(txxx.is_empty(), "{txxx:?}");
    assert_eq!(f.column(a, "year").as_deref(), Some("2024"));
    assert_eq!(f.column(a, "track_no").as_deref(), Some("3"));
    assert_eq!(f.column(a, "is_compilation").as_deref(), Some("1"));
}

#[test]
fn a_custom_field_can_be_added_renamed_and_removed() {
    let mut f = fixture();
    flac_with_serato(&f.music, "a.flac");
    f.scan();
    let song = f.id("a.flac");

    f.save(&[song], vec![set("CATALOGNUMBER", &["CAT-001"])]);
    assert_eq!(f.file("a.flac", "CATALOGNUMBER"), ["CAT-001"]);

    f.save(
        &[song],
        vec![FieldChange::Rename {
            field: "CATALOGNUMBER".into(),
            to: "CATALOG".into(),
        }],
    );
    assert!(f.file("a.flac", "CATALOGNUMBER").is_empty());
    assert_eq!(f.file("a.flac", "CATALOG"), ["CAT-001"]);
    let view = editor_view(&f.library, &[song]).unwrap();
    assert_eq!(
        f.field(&view, "CATALOG").values,
        Some(strings(&["CAT-001"]))
    );

    f.save(&[song], vec![set("CATALOG", &[])]);
    assert!(f.file("a.flac", "CATALOG").is_empty());
    // DJ Data survived all of it.
    assert_eq!(f.file("a.flac", "SERATO_MARKERS_V2").len(), 0, "never read");
    let raw = std::fs::read(f.music.join("a.flac")).unwrap();
    assert!(raw.windows(17).any(|w| w == b"SERATO_MARKERS_V2"));
}

// ---------------------------------------------------------------------------------------
// Conflicts

#[test]
fn a_field_changed_on_disk_since_it_was_shown_asks_which_wins() {
    let mut f = fixture();
    mp3(
        &f.music,
        "a.mp3",
        &[("TIT2", "Shown"), ("TALB", "Album")],
        false,
    );
    f.scan();
    let song = f.id("a.mp3");
    let view = editor_view(&f.library, &[song]).unwrap();
    let shown = f.field(&view, "TITLE").raw.clone();

    // Mp3tag rewrites the title while the editor is open (and the watcher re-reads it).
    write_tags(
        &f.music.join("a.mp3"),
        &TagEdit {
            fields: vec![FieldEdit::set("TITLE", &["On Disk"])],
            cover: None,
        },
    )
    .unwrap();
    f.scan();

    let title = |values: &[&str]| FieldChange::Set {
        field: "TITLE".into(),
        values: strings(values),
        shown: shown.clone(),
    };
    let (summary, _) = f.save(&[song], vec![title(&["Mine"]), set("ALBUM", &["New"])]);
    assert_eq!(summary.saved, 0);
    let [report] = summary.conflicts.as_slice() else {
        panic!("{summary:?}")
    };
    let SongResult::Conflict { conflicts } = &report.result else {
        panic!()
    };
    assert_eq!(
        conflicts,
        &[Conflict {
            field: "TITLE".into(),
            on_disk: strings(&["On Disk"]),
            shown: strings(&["Shown"]),
            mine: strings(&["Mine"]),
        }]
    );
    // Nothing was written to that file, not even the other field.
    assert_eq!(f.file("a.mp3", "TITLE"), ["On Disk"]);
    assert_eq!(f.file("a.mp3", "ALBUM"), ["Album"]);

    // The file's value wins: the rest is saved.
    let resolved = |keep| EditRequest {
        songs: vec![song],
        changes: vec![title(&["Mine"]), set("ALBUM", &["New"])],
        resolutions: vec![Resolution {
            song,
            field: "TITLE".into(),
            keep,
        }],
        ..EditRequest::default()
    };
    let (summary, _) = f.request(resolved(Keep::Theirs));
    assert_eq!(summary.saved, 1, "{summary:?}");
    assert_eq!(f.file("a.mp3", "TITLE"), ["On Disk"]);
    assert_eq!(f.file("a.mp3", "ALBUM"), ["New"]);
    // Mine wins.
    let (summary, _) = f.request(resolved(Keep::Mine));
    assert_eq!(summary.saved, 1, "{summary:?}");
    assert_eq!(f.file("a.mp3", "TITLE"), ["Mine"]);
}

#[test]
fn a_keep_field_expects_what_the_tag_cache_holds() {
    let mut f = fixture();
    mp3(&f.music, "a.mp3", &[("TIT2", "Cached")], false);
    f.scan();
    let song = f.id("a.mp3");
    // Changed on disk, not read yet.
    write_tags(
        &f.music.join("a.mp3"),
        &TagEdit {
            fields: vec![FieldEdit::set("TITLE", &["On Disk"])],
            cover: None,
        },
    )
    .unwrap();

    let (summary, _) = f.save(&[song], vec![set("TITLE", &["Mine"])]);
    assert_eq!(summary.conflicts.len(), 1, "{summary:?}");
    assert_eq!(f.file("a.mp3", "TITLE"), ["On Disk"]);
}

// ---------------------------------------------------------------------------------------
// What isn't written

#[test]
fn missing_and_cloud_only_songs_are_not_written_and_say_why() {
    let mut f = fixture();
    mp3(&f.music, "gone.mp3", &[("TIT2", "Gone")], false);
    mp3(&f.music, "cloud.mp3", &[("TIT2", "Cloud")], false);
    mp3(&f.music, "local.mp3", &[("TIT2", "Local")], false);
    f.scan();
    let (gone, cloud, local) = (f.id("gone.mp3"), f.id("cloud.mp3"), f.id("local.mp3"));
    std::fs::remove_file(f.music.join("gone.mp3")).unwrap();
    f.library
        .conn()
        .execute(
            "UPDATE song SET is_cloud_only = 1 WHERE id = ?1",
            [cloud.0.as_bytes()],
        )
        .unwrap();

    let view = editor_view(&f.library, &[gone, cloud, local]).unwrap();
    assert_eq!(view.cloud_only, 1);
    assert!(view.cloud_only_bytes > 0);

    let (summary, _) = f.save(&[gone, cloud, local], vec![set("ALBUM", &["X"])]);
    assert_eq!(summary.saved, 1);
    let reasons: Vec<(SongId, &SongResult)> = summary
        .skipped
        .iter()
        .map(|r| (r.song, &r.result))
        .collect();
    assert!(
        matches!(
            reasons.as_slice(),
            [(g, SongResult::Skipped { reason: a }), (c, SongResult::Skipped { reason: b })]
                if *g == gone && a.starts_with("Missing") && *c == cloud && b.starts_with("Cloud-only")
        ),
        "{reasons:?}"
    );
    assert!(f.file("cloud.mp3", "ALBUM").is_empty());
    // Skipping isn't a failure.
    assert!(summary.failed.is_empty());

    // Once the scan knows it is Missing, it is blocked up front.
    f.scan();
    let view = editor_view(&f.library, &[gone]).unwrap();
    assert!(
        view.songs[0]
            .blocked
            .as_deref()
            .unwrap()
            .starts_with("Missing")
    );

    // With the user's go-ahead the cloud-only file is written.
    let (summary, _) = f.request(EditRequest {
        songs: vec![cloud],
        changes: vec![set("ALBUM", &["X"])],
        allow_downloads: true,
        ..EditRequest::default()
    });
    assert_eq!(summary.saved, 1, "{summary:?}");
    assert_eq!(f.file("cloud.mp3", "ALBUM"), ["X"]);
    assert_eq!(f.column(cloud, "is_cloud_only").as_deref(), Some("0"));
}

#[test]
fn a_read_only_library_refuses_every_save() {
    let mut f = fixture();
    mp3(&f.music, "a.mp3", &[("TIT2", "A")], false);
    f.scan();
    let song = f.id("a.mp3");
    f.library.publish().unwrap();
    let other = AppData::at(f.dir.path().join("other")).with_device_name("Other");
    let Opened::LeaseHeld(held) = Library::open_folder(&other, &f.music).unwrap() else {
        panic!("the first device holds the lease");
    };
    let ro = held.open_read_only().unwrap();

    let refused = |r: Result<SavePlan, EditorError>| {
        assert!(
            matches!(r, Err(EditorError::Library(LibraryError::ReadOnly))),
            "{r:?}"
        );
    };
    refused(plan_edit(
        &ro,
        EditRequest {
            songs: vec![song],
            changes: vec![set("TITLE", &["B"])],
            ..EditRequest::default()
        },
    ));
    refused(plan_retry(&ro, 1, false));
    refused(plan_spelling(&ro, "artist:a", "A", false));
    refused(plan_undo(&ro, &UndoEdit::new(ro.id())));
    assert_eq!(f.file("a.mp3", "TITLE"), ["A"]);
}

// ---------------------------------------------------------------------------------------
// The Housekeeping Crate

#[test]
fn a_failed_write_goes_to_the_crate_and_retry_write_writes_it() {
    let mut f = fixture();
    mp3(&f.music, "a.mp3", &[("TIT2", "A")], false);
    f.scan();
    let song = f.id("a.mp3");
    let good = std::fs::read(f.music.join("a.mp3")).unwrap();
    // The file becomes something the guard can't write.
    std::fs::write(f.music.join("a.mp3"), b"not audio at all").unwrap();

    let (summary, undo) = f.save(
        &[song],
        vec![set("TITLE", &["B"]), set("GENRE", &["House"])],
    );
    assert_eq!(summary.failed.len(), 1, "{summary:?}");
    assert!(undo.is_empty());
    let page =
        housekeeping::items(&f.library, ItemKind::WriteFailure, Show::Active, 0, 10).unwrap();
    assert_eq!(page.total, 1);
    let failure: i64 = f
        .library
        .conn()
        .query_row("SELECT id FROM write_failure", [], |r| r.get(0))
        .unwrap();
    let fields: String = f
        .library
        .conn()
        .query_row("SELECT fields FROM write_failure", [], |r| r.get(0))
        .unwrap();
    assert_eq!(fields, r#"["TITLE","GENRE"]"#);

    // Retrying while it still fails replaces the failure.
    let (summary, _) = plan_retry(&f.library, failure, false)
        .unwrap()
        .run(&f.library)
        .unwrap();
    assert_eq!(summary.failed.len(), 1);
    let count = |f: &Fixture| -> i64 {
        f.library
            .conn()
            .query_row("SELECT count(*) FROM write_failure", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(count(&f), 1);
    assert!(matches!(
        plan_retry(&f.library, failure + 1000, false),
        Err(EditorError::NoFailure)
    ));

    // Fixed: Retry write writes the same edit and the Song leaves the Crate.
    std::fs::write(f.music.join("a.mp3"), good).unwrap();
    let failure: i64 = f
        .library
        .conn()
        .query_row("SELECT id FROM write_failure", [], |r| r.get(0))
        .unwrap();
    let (summary, _) = plan_retry(&f.library, failure, false)
        .unwrap()
        .run(&f.library)
        .unwrap();
    assert_eq!(summary.saved, 1, "{summary:?}");
    assert_eq!(f.file("a.mp3", "TITLE"), ["B"]);
    assert_eq!(f.file("a.mp3", "GENRE"), ["House"]);
    assert_eq!(count(&f), 0);
    assert!(f.column(song, "reviewed_at").is_some());
}

#[test]
fn a_failure_recorded_without_its_edit_cant_be_retried() {
    let mut f = fixture();
    mp3(&f.music, "a.mp3", &[("TIT2", "A")], false);
    f.scan();
    let song = f.id("a.mp3");
    let id = housekeeping::record_write_failure(&f.library, song, &["TITLE"], "old").unwrap();
    assert!(matches!(
        plan_retry(&f.library, id, false),
        Err(EditorError::CantRetry)
    ));
}

#[test]
fn pick_the_spelling_to_keep_writes_it_to_every_variant() {
    let mut f = fixture();
    mp3(&f.music, "a.mp3", &[("TPE1", "AC/DC, Guest")], false);
    mp3(&f.music, "b.mp3", &[("TPE1", "ac / dc")], false);
    mp3(&f.music, "c.mp3", &[("TPE1", "Other")], false);
    f.scan();
    let page =
        housekeeping::items(&f.library, ItemKind::SpellingVariant, Show::Active, 0, 10).unwrap();
    assert_eq!(page.total, 1);
    let subject = page.items[0].subject.clone();

    assert!(matches!(
        plan_spelling(&f.library, &subject, "Other", false),
        Err(EditorError::NotASpelling(_))
    ));
    let (summary, _) = plan_spelling(&f.library, &subject, "AC/DC", false)
        .unwrap()
        .run(&f.library)
        .unwrap();

    assert_eq!(summary.saved + summary.unchanged, 2, "{summary:?}");
    assert_eq!(f.file("a.mp3", "ARTIST"), ["AC/DC, Guest"]);
    assert_eq!(f.file("b.mp3", "ARTIST"), ["AC/DC"]);
    assert_eq!(f.file("c.mp3", "ARTIST"), ["Other"]);
    let page =
        housekeeping::items(&f.library, ItemKind::SpellingVariant, Show::Active, 0, 10).unwrap();
    assert_eq!(page.total, 0, "fixed at once");
}

// ---------------------------------------------------------------------------------------
// Undo and cover art

#[test]
fn undo_puts_back_the_previous_values_and_cover_of_every_song_saved() {
    let mut f = fixture();
    mp3(&f.music, "a.mp3", &[("TIT2", "A"), ("TALB", "Old")], false);
    mp3(&f.music, "b.mp3", &[("TIT2", "B")], false);
    f.scan();
    let (a, b) = (f.id("a.mp3"), f.id("b.mp3"));
    let png = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/src-tauri/icons/32x32.png"),
    )
    .unwrap();

    let (summary, undo) = f.request(EditRequest {
        songs: vec![a, b],
        changes: vec![set("ALBUM", &["New"])],
        cover: Some(CoverEdit::Replace(png.clone())),
        ..EditRequest::default()
    });
    assert_eq!(summary.saved, 2);
    assert_eq!(front_cover(&f.music.join("a.mp3")), Some(png));
    assert_eq!(undo.songs.len(), 2);

    let (summary, _) = plan_undo(&f.library, &undo)
        .unwrap()
        .run(&f.library)
        .unwrap();
    assert_eq!(summary.saved, 2, "{summary:?}");
    assert_eq!(f.file("a.mp3", "ALBUM"), ["Old"]);
    assert!(f.file("b.mp3", "ALBUM").is_empty());
    assert_eq!(front_cover(&f.music.join("a.mp3")), None);
    assert_eq!(f.cached(a, "ALBUM"), ["Old"]);
    assert_eq!(f.column(b, "album_key"), None);
}

#[test]
fn undo_leaves_a_value_changed_since_alone() {
    let mut f = fixture();
    mp3(&f.music, "a.mp3", &[("TIT2", "A")], false);
    f.scan();
    let a = f.id("a.mp3");
    let (_, undo) = f.save(&[a], vec![set("TITLE", &["B"])]);
    write_tags(
        &f.music.join("a.mp3"),
        &TagEdit {
            fields: vec![FieldEdit::set("TITLE", &["C"])],
            cover: None,
        },
    )
    .unwrap();

    let (summary, _) = plan_undo(&f.library, &undo)
        .unwrap()
        .run(&f.library)
        .unwrap();
    assert_eq!(summary.conflicts.len(), 1, "{summary:?}");
    assert_eq!(f.file("a.mp3", "TITLE"), ["C"]);
}
