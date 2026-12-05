//! The write guard's own behaviour. The format-by-format round trips are in
//! tests/dj_data_round_trip.rs.

use std::path::Path;

use super::*;
use crate::tags::tests::{flac_with_serato, mp3_with_serato};

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn title(t: &str) -> TagEdit {
    TagEdit {
        fields: vec![FieldEdit::set("TITLE", &[t])],
        cover: None,
    }
}

/// Flips one byte of `path` at the first byte after `marker` plus `skip`.
fn flip_after(path: &Path, marker: &[u8], skip: usize) -> io::Result<()> {
    let mut bytes = std::fs::read(path)?;
    let at = bytes
        .windows(marker.len())
        .position(|w| w == marker)
        .expect("marker present")
        + marker.len()
        + skip;
    bytes[at] ^= 0x5a;
    std::fs::write(path, bytes)
}

#[test]
fn a_dj_data_change_in_the_copy_rolls_the_write_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = mp3_with_serato(dir.path(), "a.mp3");
    let original = std::fs::read(&path).unwrap();
    let files = files_in(dir.path());

    // Flip a byte of the Serato Markers2 GEOB's payload in the written copy.
    let e = write_tags_with(&path, &title("New"), |copy| {
        flip_after(copy, b"Serato Markers2\0", 1)
    })
    .unwrap_err();

    assert!(
        matches!(&e, WriteError::Verification(why) if why.contains("Serato Markers2")),
        "{e}"
    );
    assert!(std::fs::read(&path).unwrap() == original, "rolled back");
    assert_eq!(files_in(dir.path()), files, "the copy is deleted");
}

#[test]
fn an_audio_change_in_the_copy_rolls_the_write_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = flac_with_serato(dir.path(), "a.flac");
    let original = std::fs::read(&path).unwrap();

    let e = write_tags_with(&path, &title("New"), |copy| {
        let mut bytes = std::fs::read(copy)?;
        let n = bytes.len();
        bytes[n - 40] ^= 0xff;
        std::fs::write(copy, bytes)
    })
    .unwrap_err();

    assert!(
        matches!(&e, WriteError::Verification(why) if why.contains("audio")),
        "{e}"
    );
    assert!(std::fs::read(&path).unwrap() == original);
}

#[test]
fn without_tampering_the_same_write_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let path = mp3_with_serato(dir.path(), "a.mp3");

    let written = write_tags_with(&path, &title("New"), |_| Ok(())).unwrap();

    assert_eq!(
        written.before.get("TITLE").collect::<Vec<_>>(),
        ["Song Title"]
    );
    assert_eq!(written.after.get("TITLE").collect::<Vec<_>>(), ["New"]);
    assert_eq!(written.after, read_file(&path).unwrap());
    assert_eq!(written.audio_key, audio_key(&path).unwrap());
}

#[test]
fn a_file_changed_during_the_save_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = mp3_with_serato(dir.path(), "a.mp3");
    let files = files_in(dir.path());
    let original = path.clone();

    // Another program rewrites the file while the copy is being verified.
    let e = write_tags_with(&path, &title("New"), |_| {
        let mut bytes = std::fs::read(&original)?;
        bytes.extend([0; 16]);
        std::fs::write(&original, bytes)
    })
    .unwrap_err();

    assert!(matches!(e, WriteError::ChangedDuringSave), "{e}");
    assert_eq!(
        read_file(&path).unwrap().get("TITLE").collect::<Vec<_>>(),
        ["Song Title"]
    );
    assert_eq!(files_in(dir.path()), files);
}

#[test]
fn a_field_that_changed_on_disk_is_a_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let path = flac_with_serato(dir.path(), "a.flac");
    let original = std::fs::read(&path).unwrap();
    let edit = TagEdit {
        fields: vec![FieldEdit {
            field: "ARTIST".into(),
            values: vec!["Three".into()],
            expected: Some(vec!["One".into()]),
        }],
        cover: None,
    };

    let e = write_tags(&path, &edit).unwrap_err();

    match e {
        WriteError::Conflict {
            field,
            on_disk,
            expected,
        } => {
            assert_eq!(field, "ARTIST");
            assert_eq!(on_disk, ["One", "Two"]);
            assert_eq!(expected, ["One"]);
        }
        e => panic!("{e}"),
    }
    assert!(std::fs::read(&path).unwrap() == original);

    // With the values the file holds, it goes through.
    let edit = TagEdit {
        fields: vec![FieldEdit {
            expected: Some(vec!["One".into(), "Two".into()]),
            ..edit.fields[0].clone()
        }],
        cover: None,
    };
    write_tags(&path, &edit).unwrap();
    assert_eq!(
        read_file(&path).unwrap().get("ARTIST").collect::<Vec<_>>(),
        ["Three"]
    );
}

#[test]
fn an_empty_edit_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = flac_with_serato(dir.path(), "a.flac");
    let original = std::fs::read(&path).unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();

    let written = write_tags(&path, &TagEdit::default()).unwrap();

    assert_eq!(written.before, written.after);
    assert!(std::fs::read(&path).unwrap() == original);
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        modified
    );
}

#[test]
fn invalid_edits_are_refused_before_reading_the_file() {
    let gone = Path::new("/nonexistent/never.flac");
    for (field, values) in [
        ("title", vec!["x"]),
        ("", vec!["x"]),
        ("A=B", vec!["x"]),
        ("TITLE", vec!["a\0b"]),
    ] {
        let edit = TagEdit {
            fields: vec![FieldEdit::set(field, &values)],
            cover: None,
        };
        assert!(
            matches!(write_tags(gone, &edit), Err(WriteError::InvalidEdit(_))),
            "{field:?}"
        );
    }
    let twice = TagEdit {
        fields: vec![FieldEdit::set("TITLE", &["a"]), FieldEdit::remove("TITLE")],
        cover: None,
    };
    assert!(matches!(
        write_tags(gone, &twice),
        Err(WriteError::InvalidEdit(_))
    ));
    for field in [
        "SERATO_MARKERS_V2",
        "serato_overview".to_uppercase().as_str(),
        "ITUNSMPB",
        "REPLAYGAIN_TRACK_GAIN",
    ] {
        let edit = TagEdit {
            fields: vec![FieldEdit::remove(field)],
            cover: None,
        };
        assert!(
            matches!(write_tags(gone, &edit), Err(WriteError::ProtectedField(_))),
            "{field}"
        );
    }
}

#[test]
fn a_cover_that_is_not_a_picture_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = flac_with_serato(dir.path(), "a.flac");
    let edit = TagEdit {
        fields: vec![],
        cover: Some(CoverEdit::Replace(b"not a picture at all".to_vec())),
    };

    assert!(matches!(
        write_tags(&path, &edit),
        Err(WriteError::InvalidEdit(_))
    ));
}

#[test]
fn a_cover_is_checked_before_anything_is_written() {
    let png = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/src-tauri/icons/32x32.png"),
    )
    .unwrap();
    assert!(check_cover(&png).is_ok());

    assert!(matches!(
        check_cover(b"not a picture at all"),
        Err(WriteError::InvalidEdit(_))
    ));
    // A WebP: a picture, but not one every player shows.
    let webp = b"RIFF\x1a\0\0\0WEBPVP8 \x0e\0\0\0\x30\x01\0\x9d\x01\x2a\x01\0\x01\0\x02\0\x34\x25";
    assert!(matches!(check_cover(webp), Err(WriteError::InvalidEdit(_))));

    let mut huge = png.clone();
    huge.resize(MAX_COVER_BYTES + 1, 0);
    let refused = check_cover(&huge).unwrap_err();
    assert!(refused.to_string().contains("too large"), "{refused}");
    // write_tags refuses it too.
    let dir = tempfile::tempdir().unwrap();
    let path = flac_with_serato(dir.path(), "a.flac");
    let edit = TagEdit {
        fields: vec![],
        cover: Some(CoverEdit::Replace(huge)),
    };
    assert!(matches!(
        write_tags(&path, &edit),
        Err(WriteError::InvalidEdit(_))
    ));
}

#[test]
fn an_unsupported_format_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, b"plain text, not audio").unwrap();

    assert!(matches!(
        write_tags(&path, &title("x")),
        Err(WriteError::Unreadable(_))
    ));
}

#[cfg(unix)]
#[test]
fn writing_through_a_symbolic_link_keeps_the_link() {
    let dir = tempfile::tempdir().unwrap();
    let target = flac_with_serato(dir.path(), "a.flac");
    let link = dir.path().join("link.flac");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    write_tags(&link, &title("Via link")).unwrap();

    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        read_file(&target).unwrap().get("TITLE").collect::<Vec<_>>(),
        ["Via link"]
    );
}

#[cfg(unix)]
#[test]
fn the_files_permissions_are_kept() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = flac_with_serato(dir.path(), "a.flac");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();

    write_tags(&path, &title("New")).unwrap();

    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
}

#[test]
fn an_mp3_with_only_id3v1_gets_an_id3v23_tag_that_keeps_its_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = crate::tags::tests::tone("tone.mp3", dir.path(), "v1.mp3");
    let mut v1 = b"TAG".to_vec();
    for (s, n) in [
        ("Old Title", 30),
        ("V1 Artist", 30),
        ("V1 Album", 30),
        ("1999", 4),
    ] {
        let mut field = s.as_bytes().to_vec();
        field.resize(n, 0);
        v1.extend(field);
    }
    v1.extend([0; 30]); // Comment.
    v1.push(255); // No genre.
    // The fixture's own (empty) ID3v2 tag is taken off.
    let mut bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"ID3"));
    let size = bytes[6..10]
        .iter()
        .fold(0usize, |n, &b| (n << 7) | usize::from(b & 0x7f));
    bytes.drain(..10 + size);
    bytes.extend(&v1);
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(
        read_file(&path).unwrap().properties.id3_version.as_deref(),
        Some("ID3v1")
    );

    let written = write_tags(&path, &title("New")).unwrap();

    assert_eq!(
        written.after.properties.id3_version.as_deref(),
        Some("ID3v2.3")
    );
    assert_eq!(written.after.get("TITLE").collect::<Vec<_>>(), ["New"]);
    assert_eq!(
        written.after.get("ARTIST").collect::<Vec<_>>(),
        ["V1 Artist"]
    );
    assert!(
        std::fs::read(&path).unwrap().ends_with(&v1),
        "ID3v1 left alone"
    );
}
