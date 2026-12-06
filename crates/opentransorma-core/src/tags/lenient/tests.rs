//! MP3s that lofty refuses but the player plays (#120), byte-built around the generated
//! tone fixture. Real music is never used.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use lofty::config::ParseOptions;
use lofty::file::AudioFile;
use lofty::mpeg::MpegFile;

use crate::audio_key::audio_key;
use crate::playback::check_decodable;
use crate::tags::write::{FieldEdit, TagEdit, WriteError, write_tags};
use crate::tags::{ReadError, UnimportableCause, read_file};

/// `tone.mp3`'s audio (its Info frame and MPEG frames), without its ID3v2 tag.
fn audio() -> Vec<u8> {
    let mp3 =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/audio/tone.mp3"))
            .unwrap();
    assert_eq!(&mp3[..3], b"ID3");
    mp3[10 + super::synchsafe(&mp3[6..10]) as usize..].to_vec()
}

/// An ID3v2.3 frame, as raw bytes.
fn frame(id: &str, flags: [u8; 2], body: &[u8]) -> Vec<u8> {
    let mut f = id.as_bytes().to_vec();
    f.extend((body.len() as u32).to_be_bytes());
    f.extend(flags);
    f.extend(body);
    f
}

/// A Latin-1 ID3v2.3 text frame.
fn text(id: &str, value: &str) -> Vec<u8> {
    let mut body = vec![0];
    body.extend(value.as_bytes());
    frame(id, [0, 0], &body)
}

/// A whole ID3v2 tag of version `major` holding `frames`.
fn tag(major: u8, frames: &[Vec<u8>]) -> Vec<u8> {
    let body = frames.concat();
    let mut t = super::tag_header(major, 0, body.len());
    t.extend(body);
    t
}

/// An ID3v1 tag with a title.
fn id3v1(title: &str) -> Vec<u8> {
    let mut v1 = b"TAG".to_vec();
    let mut field = title.as_bytes().to_vec();
    field.resize(30, 0);
    v1.extend(field);
    v1.resize(128, 0);
    v1
}

/// A title, then `bad`, then an artist.
fn with_bad_frame(bad: Vec<u8>) -> Vec<u8> {
    let frames = [text("TIT2", "A Title"), bad, text("TPE1", "An Artist")];
    [tag(3, &frames), audio()].concat()
}

/// Malformed frames lofty 0.25.5 fails the whole file on (each checked below), as
/// taggers in the wild write them.
fn bad_frames() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("invalid text encoding", frame("TALB", [0, 0], b"\x07abc")),
        (
            "UTF-16 without a BOM",
            frame("TALB", [0, 0], b"\x01a\x00b\x00"),
        ),
        (
            "UTF-16 of odd length",
            frame("TALB", [0, 0], b"\x01\xff\xfea\x00b"),
        ),
        ("invalid UTF-8", frame("TALB", [0, 0], b"\x03\xff\xfe\xfd")),
        (
            "COMM shorter than its language",
            frame("COMM", [0, 0], b"\x00en"),
        ),
        (
            "COMM with an invalid encoding",
            frame("COMM", [0, 0], b"\x09engabc\x00def"),
        ),
        (
            "TXXX with an invalid encoding",
            frame("TXXX", [0, 0], b"\x09abc\x00d"),
        ),
        (
            "USLT shorter than its language",
            frame("USLT", [0, 0], b"\x00e"),
        ),
        ("POPM without a rating", frame("POPM", [0, 0], b"abc\x00")),
        ("a year that isn't a date", text("TYER", "abcd")),
        (
            "ETCO with a bad timestamp format",
            frame("ETCO", [0, 0], b"\x05"),
        ),
        ("a truncated CHAP", frame("CHAP", [0, 0], b"ch\x00")),
        (
            "a compressed frame that isn't zlib",
            frame("TALB", [0, 0x80], b"\x00\x00\x00\x05garbage"),
        ),
        (
            "an encrypted frame",
            frame("TALB", [0, 0x40], b"\x01garbage"),
        ),
        (
            "a grouped frame with no room",
            frame("TALB", [0, 0x20], b"\x01"),
        ),
    ]
}

fn lofty_refuses(bytes: &[u8]) -> bool {
    MpegFile::read_from(&mut Cursor::new(bytes), ParseOptions::new()).is_err()
}

fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    path
}

/// An MP3 lofty refuses (a COMM frame too short for its language), for other tests.
pub(crate) fn mp3_lofty_refuses(dir: &Path, name: &str) -> PathBuf {
    write(dir, name, &with_bad_frame(frame("COMM", [0, 0], b"\x00en")))
}

#[test]
fn mp3s_lofty_refuses_but_the_player_plays_are_read_leniently() {
    let dir = tempfile::tempdir().unwrap();
    for (what, bad) in bad_frames() {
        let bytes = with_bad_frame(bad);
        assert!(lofty_refuses(&bytes), "{what}: lofty reads it after all");
        let path = write(dir.path(), "song.mp3", &bytes);
        check_decodable(&path).unwrap_or_else(|e| panic!("{what}: doesn't play: {e}"));

        let tags = read_file(&path).unwrap_or_else(|e| panic!("{what}: {e}"));

        assert!(tags.read_leniently.is_some(), "{what}");
        assert_eq!(tags.get("TITLE").collect::<Vec<_>>(), ["A Title"], "{what}");
        assert_eq!(
            tags.get("ARTIST").collect::<Vec<_>>(),
            ["An Artist"],
            "{what}"
        );
        let p = &tags.properties;
        assert_eq!(p.codec.as_deref(), Some("MP3"), "{what}");
        assert_eq!(p.sample_rate, Some(44_100), "{what}");
        assert_eq!(p.channels, Some(2), "{what}");
        assert_eq!(p.id3_version.as_deref(), Some("ID3v2.3"), "{what}");
        let ms = p
            .duration_ms
            .unwrap_or_else(|| panic!("{what}: no duration"));
        assert!((450..=600).contains(&ms), "{what}: {ms} ms");
        audio_key(&path).unwrap_or_else(|e| panic!("{what}: no audio key: {e}"));
    }
}

#[test]
fn a_wrong_ape_tag_size_at_the_end_is_read_leniently() {
    let dir = tempfile::tempdir().unwrap();
    let mut ape = b"APETAGEX".to_vec();
    ape.extend(2000u32.to_le_bytes());
    ape.extend(999_999u32.to_le_bytes());
    ape.extend(1u32.to_le_bytes());
    ape.extend([0; 12]);
    let bytes = [tag(3, &[text("TIT2", "A Title")]), audio(), ape].concat();
    assert!(lofty_refuses(&bytes));
    let path = write(dir.path(), "ape.mp3", &bytes);

    let tags = read_file(&path).unwrap();

    assert!(tags.read_leniently.is_some());
    assert_eq!(tags.get("TITLE").collect::<Vec<_>>(), ["A Title"]);
}

#[test]
fn every_frame_lofty_can_parse_is_kept_across_several_tags() {
    let dir = tempfile::tempdir().unwrap();
    let first = tag(
        4,
        &[
            text("TIT2", "A Title"),
            frame("TALB", [0, 0], b"\x07broken"),
            text("TCON", "17"),
        ],
    );
    let second = tag(3, &[text("TPE1", "An Artist"), text("TRCK", "3/12")]);
    let bytes = [first, second, audio()].concat();
    assert!(lofty_refuses(&bytes));
    let path = write(dir.path(), "two.mp3", &bytes);

    let tags = read_file(&path).unwrap();

    assert_eq!(tags.get("TITLE").collect::<Vec<_>>(), ["A Title"]);
    assert_eq!(tags.get("ALBUM").count(), 0);
    assert_eq!(tags.get("GENRE").collect::<Vec<_>>(), ["Rock"]);
    assert_eq!(tags.get("ARTIST").collect::<Vec<_>>(), ["An Artist"]);
    assert_eq!(tags.song_fields().track_no, Some(3));
    assert_eq!(tags.properties.id3_version.as_deref(), Some("ID3v2.4"));
}

#[test]
fn the_id3v1_tag_is_read_when_no_id3v2_frame_can_be() {
    let dir = tempfile::tempdir().unwrap();
    let bad = tag(3, &[frame("COMM", [0, 0], b"\x00en")]);
    let bytes = [bad, audio(), id3v1("Old Title")].concat();
    assert!(lofty_refuses(&bytes));
    let path = write(dir.path(), "v1.mp3", &bytes);

    let tags = read_file(&path).unwrap();

    assert!(tags.read_leniently.is_some());
    assert_eq!(tags.get("TITLE").collect::<Vec<_>>(), ["Old Title"]);
    assert_eq!(tags.properties.id3_version.as_deref(), Some("ID3v1"));
}

#[test]
fn the_write_guard_refuses_files_read_leniently_and_leaves_them_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = mp3_lofty_refuses(dir.path(), "song.mp3");
    let before = std::fs::read(&path).unwrap();

    let edit = TagEdit {
        fields: vec![FieldEdit::set("TITLE", &["New"])],
        cover: None,
    };
    let err = write_tags(&path, &edit).unwrap_err();

    let WriteError::ReadOnly(why) = &err else {
        panic!("not refused as read-only: {err}");
    };
    assert!(why.contains("COMM"), "{why}");
    assert!(err.to_string().contains("partly damaged"), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn padding_or_junk_after_the_tag_beyond_lofty_s_default_window_reads_and_writes_normally() {
    let dir = tempfile::tempdir().unwrap();
    let title = tag(3, &[text("TIT2", "A Title")]);
    for (what, gap) in [("zeros", vec![0u8; 5000]), ("junk", vec![0x55u8; 5000])] {
        let bytes = [title.clone(), gap, audio()].concat();
        let path = write(dir.path(), "gap.mp3", &bytes);

        let tags = read_file(&path).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(tags.read_leniently.is_none(), "{what}");
        assert_eq!(tags.get("TITLE").collect::<Vec<_>>(), ["A Title"], "{what}");

        let key = audio_key(&path).unwrap();
        let edit = TagEdit {
            fields: vec![FieldEdit::set("TITLE", &["New Title"])],
            cover: None,
        };
        let written = write_tags(&path, &edit).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(
            written.after.get("TITLE").collect::<Vec<_>>(),
            ["New Title"]
        );
        assert_eq!(audio_key(&path).unwrap(), key, "{what}");
        check_decodable(&path).unwrap();
    }
}

#[test]
fn files_neither_lofty_nor_the_player_can_read_keep_their_cause() {
    let dir = tempfile::tempdir().unwrap();
    let cause = |name: &str, bytes: &[u8]| match read_file(&write(dir.path(), name, bytes)) {
        Err(ReadError::Unimportable(why)) => (why.cause, why.detail),
        other => panic!("{name}: {other:?}"),
    };

    assert_eq!(cause("empty.mp3", b"").0, UnimportableCause::Empty);
    assert_eq!(
        cause("text.mp3", b"definitely not an mp3").0,
        UnimportableCause::NotAudio
    );
    // An ID3v2.5 header: the player stops at it too.
    let mut v5 = tag(3, &[text("TIT2", "A Title")]);
    v5[3] = 5;
    let (c, detail) = cause("v5.mp3", &[v5, audio()].concat());
    assert_eq!(c, UnimportableCause::Damaged);
    assert!(detail.contains("failed to parse Mpeg file"), "{detail}");
    assert!(detail.contains("invalid version"), "{detail}");
}
