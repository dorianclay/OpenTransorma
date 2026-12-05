//! The DJ Data round-trip suite (docs/spec/tag-editing.md, "Saving"; run in CI on every
//! OS by `cargo test`, docs/spec/packaging.md).
//!
//! Every fixture is put through every edit with [`write_tags`]. After each one:
//!
//! - the DJ Data fingerprint, read by the core's own parser (not lofty), is identical:
//!   same items, same order, byte-identical payloads;
//! - the audio key is identical;
//! - the ID3 version is the one that was read (ID3v2.3 for an MP3 that had no tag);
//! - the edit reads back, and nothing else changed;
//! - no temporary file is left behind.
//!
//! A fixture whose DJ Data lofty would lose must instead be refused with the file left
//! byte-identical.

mod dj_data;

use std::path::{Path, PathBuf};

use lofty::file::TaggedFileExt;
use lofty::picture::PictureType;
use opentransorma_core::audio_key::audio_key;
use opentransorma_core::tags::write::{CoverEdit, FieldEdit, TagEdit, WriteError, write_tags};
use opentransorma_core::tags::{DjFingerprint, dj_fingerprint, read_file};

use dj_data::*;

struct Fixture {
    name: &'static str,
    /// Builds the file in the folder.
    build: fn(&Path) -> PathBuf,
    /// How many DJ Data items the fingerprint must find.
    dj_items: usize,
    /// The ID3 version after a write (`None` for formats without ID3).
    id3: Option<&'static str>,
}

fn fixtures() -> Vec<Fixture> {
    vec![
        Fixture {
            name: "mp3, ID3v2.4, Serato GEOBs + Mixed In Key GEOB + RVA2 SeratoGain",
            build: |d| {
                mp3_with(
                    d,
                    "v24.mp3",
                    &id3_tag(4, &serato_id3_frames(4, true), 2048, false),
                )
            },
            dj_items: 8 + 1 + 1, // GEOBs, RVA2, TXXX:SERATO_PLAYCOUNT
            id3: Some("ID3v2.4"),
        },
        Fixture {
            name: "mp3, ID3v2.3, Serato GEOBs + Mixed In Key GEOB + RVA2 SeratoGain + sort frames",
            build: |d| {
                mp3_with(
                    d,
                    "v23.mp3",
                    &id3_tag(3, &serato_id3_frames(3, true), 1024, false),
                )
            },
            dj_items: 8 + 1 + 1, // GEOBs, RVA2, TXXX:SERATO_PLAYCOUNT
            id3: Some("ID3v2.3"),
        },
        Fixture {
            name: "mp3, ID3v2.3, unsynchronised, no padding",
            build: |d| {
                mp3_with(
                    d,
                    "unsync.mp3",
                    &id3_tag(3, &serato_id3_frames(3, true), 0, true),
                )
            },
            dj_items: 8 + 1 + 1, // GEOBs, RVA2, TXXX:SERATO_PLAYCOUNT
            id3: Some("ID3v2.3"),
        },
        Fixture {
            name: "mp3 with no tag",
            build: |d| mp3_with(d, "bare.mp3", &[]),
            dj_items: 0,
            id3: Some("ID3v2.3"),
        },
        Fixture {
            name: "wav, lower-case `id3 ` chunk (ID3v2.3) after an odd-sized junk chunk",
            build: |d| {
                wav_with(
                    d,
                    "a.wav",
                    b"id3 ",
                    &id3_tag(3, &serato_id3_frames(3, false), 513, false),
                )
            },
            dj_items: 7 + 1 + 1,
            id3: Some("ID3v2.3"),
        },
        Fixture {
            name: "wav, `ID3 ` chunk (ID3v2.4)",
            build: |d| {
                wav_with(
                    d,
                    "b.wav",
                    b"ID3 ",
                    &id3_tag(4, &serato_id3_frames(4, false), 100, false),
                )
            },
            dj_items: 7 + 1 + 1,
            id3: Some("ID3v2.4"),
        },
        Fixture {
            name: "aiff, `ID3 ` chunk (ID3v2.4)",
            build: |d| {
                aiff_with(
                    d,
                    "a.aiff",
                    &id3_tag(4, &serato_id3_frames(4, false), 1024, false),
                )
            },
            dj_items: 7 + 1 + 1,
            id3: Some("ID3v2.4"),
        },
        Fixture {
            name: "aiff, `ID3 ` chunk (ID3v2.3)",
            build: |d| {
                aiff_with(
                    d,
                    "b.aiff",
                    &id3_tag(3, &serato_id3_frames(3, false), 0, false),
                )
            },
            dj_items: 7 + 1 + 1,
            id3: Some("ID3v2.3"),
        },
        Fixture {
            name: "m4a (AAC), ----:com.serato.dj atoms",
            build: |d| m4a_with_serato("tone-aac.m4a", d, "aac.m4a"),
            dj_items: 9,
            id3: None,
        },
        Fixture {
            name: "m4a (ALAC), ----:com.serato.dj atoms",
            build: |d| m4a_with_serato("tone-alac.m4a", d, "alac.m4a"),
            dj_items: 9,
            id3: None,
        },
        Fixture {
            name: "flac, SERATO_* comments",
            build: |d| vorbis_with_serato("tone.flac", d, "a.flac", true),
            dj_items: 7,
            id3: None,
        },
        Fixture {
            name: "ogg, serato_* comments",
            build: |d| vorbis_with_serato("tone.ogg", d, "a.ogg", false),
            dj_items: 7,
            id3: None,
        },
        Fixture {
            name: "opus, serato_* comments",
            build: |d| vorbis_with_serato("tone.opus", d, "a.opus", false),
            dj_items: 7,
            id3: None,
        },
    ]
}

fn edits() -> Vec<(&'static str, TagEdit)> {
    let fields = |f: Vec<FieldEdit>| TagEdit {
        fields: f,
        cover: None,
    };
    vec![
        (
            "rewrite the same title",
            fields(vec![FieldEdit::set("TITLE", &["Original Title"])]),
        ),
        (
            "edit the title",
            fields(vec![FieldEdit::set(
                "TITLE",
                &["Nouveau titre — Ünïcødé ✓"],
            )]),
        ),
        (
            "set a multi-value Style",
            fields(vec![FieldEdit::set("STYLE", &["Deep House", "Tech House"])]),
        ),
        (
            "set a multi-value Artist",
            fields(vec![FieldEdit::set(
                "ARTIST",
                &["Charli xcx", "Billie Eilish"],
            )]),
        ),
        ("remove the album", fields(vec![FieldEdit::remove("ALBUM")])),
        // ID3v2.4-only frames (TSOP, TMOO), which lofty alone drops from ID3v2.3.
        (
            "edit a sort field",
            fields(vec![FieldEdit::set("ARTISTSORT", &["Artist, The"])]),
        ),
        (
            "set the mood",
            fields(vec![FieldEdit::set("MOOD", &["Dark"])]),
        ),
        (
            "add a custom field",
            fields(vec![FieldEdit::set("CATALOGNUMBER", &["CAT-001"])]),
        ),
        (
            "set the track number and total",
            fields(vec![
                FieldEdit::set("TRACKNUMBER", &["3"]),
                FieldEdit::set("TRACKTOTAL", &["12"]),
            ]),
        ),
        (
            "replace the front cover",
            TagEdit {
                fields: vec![],
                cover: Some(CoverEdit::Replace(png_2x2())),
            },
        ),
        (
            "remove the front cover",
            TagEdit {
                fields: vec![],
                cover: Some(CoverEdit::Remove),
            },
        ),
        (
            "everything at once",
            TagEdit {
                fields: vec![
                    FieldEdit::set("TITLE", &["All"]),
                    FieldEdit::set("GENRE", &["Techno", "Electro"]),
                    FieldEdit::set("COMMENT", &["a comment"]),
                    FieldEdit::set("DATE", &["2024-06-07"]),
                    FieldEdit::remove("STYLE"),
                ],
                cover: Some(CoverEdit::Replace(png_2x2())),
            },
        ),
    ]
}

/// The front cover, read with lofty. MP4 pictures carry no type; the first is the front
/// cover.
fn front_cover(path: &Path) -> Option<Vec<u8>> {
    let file = lofty::read_from_path(path).unwrap();
    let is_mp4 = file.file_type() == lofty::file::FileType::Mp4;
    file.tags()
        .iter()
        .flat_map(|t| t.pictures())
        .enumerate()
        .find(|(i, p)| p.pic_type() == PictureType::CoverFront || (is_mp4 && *i == 0))
        .map(|(_, p)| p.data().to_vec())
}

fn values(path: &Path, field: &str) -> Vec<String> {
    read_file(path)
        .unwrap()
        .get(field)
        .map(str::to_owned)
        .collect()
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn every_fixture_round_trips_every_edit_with_dj_data_byte_identical() {
    let mut failures = Vec::new();
    for fixture in fixtures() {
        for (edit_name, edit) in edits() {
            let dir = tempfile::tempdir().unwrap();
            let path = (fixture.build)(dir.path());
            let fp = dj_fingerprint(&path).unwrap();
            assert_eq!(
                fp.items.len(),
                fixture.dj_items,
                "{}: the fixture's DJ Data as parsed: {fp:?}",
                fixture.name
            );
            let key = audio_key(&path).unwrap();
            let before = read_file(&path).unwrap();
            let files = files_in(dir.path());

            let result = write_tags(&path, &edit);

            let label = format!("{} / {edit_name}", fixture.name);
            if let Err(e) = result {
                failures.push(format!("{label}: {e}"));
                continue;
            }
            assert_eq!(dj_fingerprint(&path).unwrap(), fp, "{label}: DJ Data");
            assert_eq!(audio_key(&path).unwrap(), key, "{label}: audio");
            assert_eq!(files_in(dir.path()), files, "{label}: temporary files");
            let after = read_file(&path).unwrap();
            // An edit that leaves a tag-less MP3 with no fields writes no tag.
            if !(before.values.is_empty() && after.values.is_empty()) {
                assert_eq!(
                    after.properties.id3_version.as_deref(),
                    fixture.id3,
                    "{label}: ID3 version"
                );
            }
            for f in &edit.fields {
                if f.field == "TRACKNUMBER" || f.field == "TRACKTOTAL" {
                    assert_eq!(after.song_fields().track_no, Some(3), "{label}");
                    continue;
                }
                let want: Vec<&str> = f.values.iter().map(String::as_str).collect();
                assert_eq!(values(&path, &f.field), want, "{label}: {}", f.field);
            }
            for v in &before.values {
                let edited = edit.fields.iter().any(|f| {
                    f.field == v.field
                        || (f.field.starts_with("TRACK") && v.field.starts_with("TRACK"))
                });
                if !edited {
                    assert!(
                        after.values.contains(v),
                        "{label}: lost {v:?}; now {:?}",
                        after.values
                    );
                }
            }
            match &edit.cover {
                Some(CoverEdit::Replace(png)) => {
                    assert_eq!(front_cover(&path).as_ref(), Some(png), "{label}: cover");
                }
                Some(CoverEdit::Remove) => {
                    assert_eq!(front_cover(&path), None, "{label}: cover");
                }
                None if fixture.dj_items > 0 => {
                    assert_eq!(
                        front_cover(&path).as_deref(),
                        Some(PNG_1X1),
                        "{label}: the cover was kept"
                    );
                }
                None => {}
            }
        }
    }
    assert!(
        failures.is_empty(),
        "writes refused:\n{}",
        failures.join("\n")
    );
}

#[test]
fn a_second_identical_save_is_byte_identical() {
    for fixture in fixtures() {
        let dir = tempfile::tempdir().unwrap();
        let path = (fixture.build)(dir.path());
        let edit = TagEdit {
            fields: vec![FieldEdit::set("TITLE", &["Twice"])],
            cover: None,
        };
        write_tags(&path, &edit).unwrap();
        let first = std::fs::read(&path).unwrap();
        write_tags(&path, &edit).unwrap();
        assert!(
            std::fs::read(&path).unwrap() == first,
            "{}: the second save changed the file",
            fixture.name
        );
    }
}

/// Writes `edit` and expects it refused with the file byte-identical and no temporary
/// file left behind.
fn assert_refused(path: &Path, edit: &TagEdit) -> WriteError {
    let dir = path.parent().unwrap();
    let bytes = std::fs::read(path).unwrap();
    let files = files_in(dir);
    let e = write_tags(path, edit).expect_err("the write must be refused");
    assert!(std::fs::read(path).unwrap() == bytes, "the file changed");
    assert_eq!(files_in(dir), files, "temporary files");
    e
}

fn title(t: &str) -> TagEdit {
    TagEdit {
        fields: vec![FieldEdit::set("TITLE", &[t])],
        cover: None,
    }
}

#[test]
fn fully_identical_duplicate_geobs_are_refused_because_lofty_merges_them() {
    let dir = tempfile::tempdir().unwrap();
    let markers = frame(
        4,
        "GEOB",
        &geob(
            "application/octet-stream",
            "",
            "Serato Markers2",
            &payload(5, 470),
        ),
    );
    let tag = id3_tag(
        4,
        &[frame(4, "TIT2", &text(4, "T")), markers.clone(), markers],
        0,
        false,
    );
    let path = mp3_with(dir.path(), "dup.mp3", &tag);
    assert_eq!(dj_fingerprint(&path).unwrap().items.len(), 2);

    let e = assert_refused(&path, &title("New"));

    assert!(
        matches!(&e, WriteError::Verification(why) if why.contains("Serato Markers2")),
        "{e}"
    );
}

/// The frames of the file at `path` other than `except`, in order.
fn frames_except(path: &Path, except: &str) -> Vec<(String, [u8; 2], Vec<u8>)> {
    id3_frames(&std::fs::read(path).unwrap())
        .into_iter()
        .filter(|(id, _, _)| id != except)
        .collect()
}

#[test]
fn untouched_frames_of_an_id3v23_tag_stay_byte_identical() {
    // lofty alone drops ID3v2.4-only frames (TSOP, TSOA, TSOT, TMOO, RVA2…) when it
    // writes ID3v2.3, but iTunes, Mp3tag and Serato put them in v2.3 tags (#81).
    for name in ["mp3", "wav", "aiff"] {
        let mut frames = serato_id3_frames(3, name == "mp3");
        let mut read_only = frame(3, "TSST", &text(3, "Disc Subtitle"));
        read_only[8] = 0x20; // The "read only" flag, which must survive.
        frames.extend([
            read_only,
            frame(3, "TPRO", &text(3, "2020 A Label")),
            frame(3, "XSOP", &text(3, "One, Artist")), // Unknown to lofty.
            // A frame with the first placeholder ID the save uses internally.
            frame(3, "TZ00", &text(3, "not a placeholder")),
        ]);
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let path = match name {
            "mp3" => mp3_with(d, "a.mp3", &id3_tag(3, &frames, 64, false)),
            "wav" => wav_with(d, "a.wav", b"id3 ", &id3_tag(3, &frames, 0, false)),
            _ => aiff_with(d, "a.aiff", &id3_tag(3, &frames, 7, false)),
        };
        let before = frames_except(&path, "TIT2");
        assert!(before.iter().any(|(id, _, _)| id == "RVA2"), "{name}");

        write_tags(&path, &title("New")).unwrap();

        assert_eq!(frames_except(&path, "TIT2"), before, "{name}");
        assert_eq!(values(&path, "TITLE"), ["New"], "{name}");
        let after = read_file(&path).unwrap();
        assert_eq!(after.properties.id3_version.as_deref(), Some("ID3v2.3"));
        assert_eq!(values(&path, "ARTISTSORT"), ["One, Artist"], "{name}");
    }
}

#[test]
fn sort_fields_in_an_id3v23_tag_can_be_edited_and_added() {
    let dir = tempfile::tempdir().unwrap();
    let path = mp3_with(
        dir.path(),
        "a.mp3",
        &id3_tag(3, &serato_id3_frames(3, true), 0, false),
    );
    let fp = dj_fingerprint(&path).unwrap();
    let before = frames_except(&path, "TSOP");

    write_tags(
        &path,
        &TagEdit {
            fields: vec![FieldEdit::set("ARTISTSORT", &["Artist, The"])],
            cover: None,
        },
    )
    .unwrap();

    assert_eq!(values(&path, "ARTISTSORT"), ["Artist, The"]);
    assert_eq!(frames_except(&path, "TSOP"), before);
    assert_eq!(dj_fingerprint(&path).unwrap(), fp);
    let tsop: Vec<_> = id3_frames(&std::fs::read(&path).unwrap())
        .into_iter()
        .filter(|(id, _, _)| id == "TSOP")
        .collect();
    assert_eq!(tsop.len(), 1);
    // Written for ID3v2.3: UTF-16 with a BOM (v2.3 has no UTF-8).
    assert_eq!(tsop[0].2[0], 1, "{tsop:?}");

    // A tag-less MP3 gets an ID3v2.3 tag, which keeps a new sort field.
    let bare = mp3_with(dir.path(), "bare.mp3", &[]);
    write_tags(
        &bare,
        &TagEdit {
            fields: vec![
                FieldEdit::set("TITLE", &["T"]),
                FieldEdit::set("ALBUMSORT", &["Album, The"]),
            ],
            cover: None,
        },
    )
    .unwrap();
    assert_eq!(values(&bare, "ALBUMSORT"), ["Album, The"]);
    assert_eq!(
        read_file(&bare).unwrap().properties.id3_version.as_deref(),
        Some("ID3v2.3")
    );
}

#[test]
fn an_id3v22_tag_keeps_its_sort_frames_when_it_becomes_id3v23() {
    let dir = tempfile::tempdir().unwrap();
    let t = |v: &str| text(3, v); // Latin-1 text: the same body in v2.2.
    let tag = id3_tag(
        2,
        &[
            frame_v22("TT2", &t("Old")),
            frame_v22("TP1", &t("Artist One")),
            frame_v22("TSP", &t("One, Artist")),
            frame_v22("TSA", &t("Album, An")),
            frame_v22("TST", &t("Old, The")),
        ],
        16,
        false,
    );
    let path = mp3_with(dir.path(), "v22.mp3", &tag);
    assert_eq!(values(&path, "ARTISTSORT"), ["One, Artist"]);

    write_tags(&path, &title("New")).unwrap();

    let after = read_file(&path).unwrap();
    assert_eq!(after.properties.id3_version.as_deref(), Some("ID3v2.3"));
    assert_eq!(values(&path, "TITLE"), ["New"]);
    assert_eq!(values(&path, "ARTISTSORT"), ["One, Artist"]);
    assert_eq!(values(&path, "ALBUMSORT"), ["Album, An"]);
    assert_eq!(values(&path, "TITLESORT"), ["Old, The"]);
    let ids: Vec<String> = id3_frames(&std::fs::read(&path).unwrap())
        .into_iter()
        .map(|(id, _, _)| id)
        .collect();
    for id in ["TSOP", "TSOA", "TSOT"] {
        assert!(ids.iter().any(|i| i == id), "{id} in {ids:?}");
    }
}

#[test]
fn dj_data_can_never_be_edited() {
    let dir = tempfile::tempdir().unwrap();
    let path = vorbis_with_serato("tone.flac", dir.path(), "a.flac", true);
    for field in ["SERATO_MARKERS_V2", "SERATO_NEW", "ITUNSMPB", "LYRICS"] {
        let e = assert_refused(
            &path,
            &TagEdit {
                fields: vec![FieldEdit::remove(field)],
                cover: None,
            },
        );
        assert!(matches!(e, WriteError::ProtectedField(_)), "{field}: {e}");
    }
}

#[test]
fn the_fingerprint_sees_every_kind_of_dj_data_item() {
    let dir = tempfile::tempdir().unwrap();
    let path = mp3_with(
        dir.path(),
        "a.mp3",
        &id3_tag(4, &serato_id3_frames(4, true), 0, false),
    );
    let fp: DjFingerprint = dj_fingerprint(&path).unwrap();
    let ids: Vec<(&str, &str, Option<&str>)> = fp
        .items
        .iter()
        .map(|i| (i.id.as_str(), i.description.as_str(), i.mime.as_deref()))
        .collect();
    let octet = Some("application/octet-stream");
    assert_eq!(
        ids,
        [
            ("TXXX", "SERATO_PLAYCOUNT", None),
            ("GEOB", "Serato Analysis", octet),
            ("GEOB", "Serato Autotags", octet),
            ("GEOB", "Serato BeatGrid", octet),
            ("GEOB", "Serato Markers_", octet),
            ("GEOB", "Serato Markers2", octet),
            ("GEOB", "Serato Markers2", Some("application/json")),
            ("GEOB", "Serato Overview", octet),
            ("GEOB", "Serato Offsets_", octet),
            ("RVA2", "SeratoGain", None),
        ]
    );

    let m4a = m4a_with_serato("tone-aac.m4a", dir.path(), "a.m4a");
    let names: Vec<String> = dj_fingerprint(&m4a)
        .unwrap()
        .items
        .iter()
        .map(|i| format!("{}:{}", i.id, i.description))
        .collect();
    assert!(names.contains(&"----:markersv2".to_owned()), "{names:?}");

    let ogg = vorbis_with_serato("tone.ogg", dir.path(), "a.ogg", false);
    let keys: Vec<String> = dj_fingerprint(&ogg)
        .unwrap()
        .items
        .iter()
        .map(|i| i.description.clone())
        .collect();
    assert!(keys.contains(&"serato_markers_v2".to_owned()), "{keys:?}");
}
