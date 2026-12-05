//! Tests build their files from the generated sine-tone fixtures, writing Tags into
//! them with lofty. Real music is never used.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use lofty::TextEncoding;
use lofty::config::WriteOptions;
use lofty::id3::v2::{
    BinaryFrame, ExtendedTextFrame, Frame, FrameId, GeneralEncapsulatedObject, Id3v2Tag,
    TextInformationFrame,
};
use lofty::mp4::{Atom, AtomData, AtomIdent, DataType, Ilst};
use lofty::ogg::tag::VorbisComments;
use lofty::prelude::*;

use super::*;

/// Copies a generated tone fixture (see tests/fixtures/audio) into `dir` as `name`.
pub(crate) fn tone(fixture: &str, dir: &Path, name: &str) -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/audio")
        .join(fixture);
    let dest = dir.join(name);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::copy(src, &dest).unwrap();
    dest
}

fn freeform(mean: &str, name: &str, data: AtomData) -> Atom<'static> {
    Atom::new(
        AtomIdent::Freeform {
            mean: Cow::Owned(mean.to_owned()),
            name: Cow::Owned(name.to_owned()),
        },
        data,
    )
}

/// An m4a with ordinary Tags, a custom `STYLE`, and Serato DJ Data as both a text and
/// a binary freeform atom.
pub(crate) fn m4a_with_serato(dir: &Path, name: &str, title: &str) -> PathBuf {
    let path = tone("tone-aac.m4a", dir, name);
    let mut ilst = Ilst::new();
    ilst.set_title(title.into());
    ilst.set_artist("Charli xcx, Billie Eilish".into());
    ilst.set_album("Brat".into());
    ilst.insert(Atom::new(
        AtomIdent::Fourcc(*b"aART"),
        AtomData::UTF8("Charli xcx".into()),
    ));
    ilst.set_track(3);
    ilst.set_track_total(15);
    ilst.set_disk(1);
    ilst.insert(Atom::new(
        AtomIdent::Fourcc(*b"\xa9day"),
        AtomData::UTF8("2024-06-07".into()),
    ));
    ilst.insert(Atom::new(AtomIdent::Fourcc(*b"cpil"), AtomData::Bool(true)));
    ilst.insert(freeform(
        "com.apple.iTunes",
        "STYLE",
        AtomData::UTF8("Hyperpop".into()),
    ));
    ilst.insert(freeform(
        "com.apple.iTunes",
        "ISRC",
        AtomData::UTF8("GBAHT2400001".into()),
    ));
    ilst.insert(freeform(
        "com.serato.dj",
        "markersv2",
        AtomData::UTF8("YXBwbGljYXRpb24vb2N0ZXQtc3RyZWFt".into()),
    ));
    ilst.insert(freeform(
        "com.serato.dj",
        "beatgrid",
        AtomData::Unknown {
            code: DataType::Reserved,
            data: vec![1, 0, 0, 0, 0, 1, 0x42, 0xf0],
        },
    ));
    ilst.save_to_path(&path, WriteOptions::default()).unwrap();
    path
}

/// An mp3 with ID3v2.4 Tags, a multi-value artist, a `TXXX:STYLE`, Serato GEOB DJ Data
/// and a Serato `TXXX`.
pub(crate) fn mp3_with_serato(dir: &Path, name: &str) -> PathBuf {
    let path = tone("tone.mp3", dir, name);
    let mut tag = Id3v2Tag::new();
    tag.set_title("Song Title".into());
    tag.insert(Frame::Text(TextInformationFrame::new(
        FrameId::new("TPE1").unwrap(),
        TextEncoding::UTF8,
        "First\0Second",
    )));
    tag.set_album("An Album".into());
    tag.insert(Frame::Text(TextInformationFrame::new(
        FrameId::new("TPE2").unwrap(),
        TextEncoding::UTF8,
        "Album Artist",
    )));
    tag.insert(Frame::Text(TextInformationFrame::new(
        FrameId::new("TRCK").unwrap(),
        TextEncoding::UTF8,
        "7/12",
    )));
    tag.insert(Frame::Text(TextInformationFrame::new(
        FrameId::new("TCON").unwrap(),
        TextEncoding::UTF8,
        "17",
    )));
    tag.insert(Frame::Text(TextInformationFrame::new(
        FrameId::new("TIT1").unwrap(),
        TextEncoding::UTF8,
        "Peak time",
    )));
    tag.insert(Frame::UserText(ExtendedTextFrame::new(
        TextEncoding::UTF8,
        "STYLE",
        "Deep House",
    )));
    tag.insert(Frame::UserText(ExtendedTextFrame::new(
        TextEncoding::UTF8,
        "SERATO_PLAYCOUNT",
        "4",
    )));
    let geob = GeneralEncapsulatedObject::new(
        TextEncoding::Latin1,
        Some("application/octet-stream".into()),
        None,
        Some("Serato Markers2".into()),
        vec![1, 1, 0, 0xff, 0x42],
    );
    tag.insert(Frame::Binary(BinaryFrame::new(
        FrameId::new("GEOB").unwrap(),
        geob.as_bytes(WriteOptions::default()).unwrap(),
    )));
    tag.save_to_path(&path, WriteOptions::default()).unwrap();
    path
}

/// A FLAC with repeated (natively multi-valued) Vorbis Comments and Serato comments.
pub(crate) fn flac_with_serato(dir: &Path, name: &str) -> PathBuf {
    let path = tone("tone.flac", dir, name);
    let mut tag = VorbisComments::new();
    tag.push("TITLE".into(), "Flac Title".into());
    tag.push("ARTIST".into(), "One".into());
    tag.push("ARTIST".into(), "Two".into());
    tag.push("ALBUM ARTIST".into(), "Both".into());
    tag.push("DATE".into(), "1999-03-01".into());
    tag.push("DISCNUMBER".into(), "2".into());
    tag.push("STYLE".into(), "Trance".into());
    tag.push("SERATO_MARKERS_V2".into(), "YXBwbGljYXRpb24=".into());
    tag.save_to_path(&path, WriteOptions::default()).unwrap();
    path
}

fn fields(tags: &FileTags) -> Vec<(&str, &str)> {
    tags.values
        .iter()
        .map(|v| (v.field.as_str(), v.value.as_str()))
        .collect()
}

#[test]
fn reads_every_text_tag_from_an_m4a_but_no_dj_data() {
    let dir = tempfile::tempdir().unwrap();
    let path = m4a_with_serato(dir.path(), "a.m4a", "A Title");

    let tags = read_file(&path).unwrap();

    let f = fields(&tags);
    assert!(f.contains(&("TITLE", "A Title")), "{f:?}");
    assert!(f.contains(&("ARTIST", "Charli xcx, Billie Eilish")));
    assert!(f.contains(&("ALBUMARTIST", "Charli xcx")));
    assert!(f.contains(&("STYLE", "Hyperpop")));
    assert!(f.contains(&("TRACKNUMBER", "3")));
    assert!(f.contains(&("TRACKTOTAL", "15")));
    assert!(f.contains(&("COMPILATION", "1")));
    assert!(
        !f.iter().any(|(k, v)| k.to_lowercase().contains("serato")
            || k.to_lowercase().contains("markers")
            || k.to_lowercase().contains("beatgrid")
            || v.contains("YXBw")),
        "DJ Data leaked: {f:?}"
    );
    assert_eq!(tags.properties.codec.as_deref(), Some("AAC"));
    assert!(tags.properties.duration_ms.is_some_and(|d| d > 300));
    assert!(tags.properties.sample_rate.is_some());
    assert_eq!(tags.properties.id3_version, None);
}

#[test]
fn copies_the_single_valued_facet_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = m4a_with_serato(dir.path(), "a.m4a", "A Title");

    let fields = read_file(&path).unwrap().song_fields();

    assert_eq!(
        fields,
        SongFields {
            title: Some("A Title".into()),
            album: Some("Brat".into()),
            album_artist: Some("Charli xcx".into()),
            year: Some(2024),
            track_no: Some(3),
            disc_no: Some(1),
            is_compilation: true,
            isrc: Some("GBAHT2400001".into()),
        }
    );
}

#[test]
fn reads_id3v2_frames_and_drops_geob_and_serato() {
    let dir = tempfile::tempdir().unwrap();
    let path = mp3_with_serato(dir.path(), "a.mp3");

    let tags = read_file(&path).unwrap();

    let f = fields(&tags);
    assert!(f.contains(&("TITLE", "Song Title")), "{f:?}");
    // ID3v2.4 multi-value frames hold several values natively.
    assert_eq!(tags.get("ARTIST").collect::<Vec<_>>(), ["First", "Second"]);
    assert!(f.contains(&("ALBUMARTIST", "Album Artist")));
    assert!(f.contains(&("TRACKNUMBER", "7/12")), "{f:?}");
    assert!(
        f.contains(&("GENRE", "Rock")),
        "numeric genre resolved: {f:?}"
    );
    assert!(f.contains(&("GROUPING", "Peak time")));
    assert!(f.contains(&("STYLE", "Deep House")));
    assert!(
        !f.iter()
            .any(|(k, _)| k.contains("SERATO") || k.contains("GEOB")),
        "{f:?}"
    );
    assert_eq!(tags.properties.codec.as_deref(), Some("MP3"));
    assert_eq!(tags.properties.id3_version.as_deref(), Some("ID3v2.4"));
    assert_eq!(tags.song_fields().track_no, Some(7));
}

#[test]
fn reads_vorbis_comments_with_native_multi_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = flac_with_serato(dir.path(), "a.flac");

    let tags = read_file(&path).unwrap();

    assert_eq!(tags.get("ARTIST").collect::<Vec<_>>(), ["One", "Two"]);
    assert_eq!(tags.get("ALBUMARTIST").collect::<Vec<_>>(), ["Both"]);
    assert_eq!(tags.get("STYLE").collect::<Vec<_>>(), ["Trance"]);
    assert_eq!(tags.get("SERATO_MARKERS_V2").count(), 0);
    let song = tags.song_fields();
    assert_eq!(song.year, Some(1999));
    assert_eq!(song.disc_no, Some(2));
    assert_eq!(tags.properties.codec.as_deref(), Some("FLAC"));
    assert_eq!(tags.properties.bit_depth, Some(16));
}

#[test]
fn reads_properties_of_every_fixture_format() {
    let dir = tempfile::tempdir().unwrap();
    for (fixture, codec) in [
        ("tone-aac.m4a", "AAC"),
        ("tone-alac.m4a", "ALAC"),
        ("tone.aiff", "PCM"),
        ("tone.flac", "FLAC"),
        ("tone.mp3", "MP3"),
        ("tone.ogg", "Vorbis"),
        ("tone.opus", "Opus"),
        ("tone.wav", "PCM"),
    ] {
        let path = tone(fixture, dir.path(), fixture);
        let tags = read_file(&path).unwrap_or_else(|e| panic!("{fixture}: {e}"));
        assert_eq!(tags.properties.codec.as_deref(), Some(codec), "{fixture}");
        assert!(
            tags.properties.duration_ms.is_some_and(|d| d > 300),
            "{fixture}: {:?}",
            tags.properties
        );
    }
}

#[test]
fn a_file_that_is_not_audio_is_unimportable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fake.mp3");
    std::fs::write(&path, b"this is not audio at all").unwrap();

    assert!(matches!(read_file(&path), Err(ReadError::Unimportable(_))));
}

#[test]
fn a_missing_file_is_an_io_error() {
    let dir = tempfile::tempdir().unwrap();

    assert!(matches!(
        read_file(&dir.path().join("gone.flac")),
        Err(ReadError::Io(_))
    ));
}

#[cfg(target_os = "macos")]
#[test]
fn a_refused_download_means_cloud_only() {
    let e = std::io::Error::from_raw_os_error(libc::EDEADLK);
    assert!(matches!(ReadError::from_io(e), ReadError::CloudOnly));
    // Also when lofty wraps it.
    let wrapped: Box<dyn std::error::Error> = Box::new(lofty::error::FileParseError::from(
        std::io::Error::from_raw_os_error(libc::EDEADLK),
    ));
    assert!(matches!(classify(&*wrapped), ReadError::CloudOnly));
}

#[test]
fn parses_years_and_numbers() {
    assert_eq!(parse_year("2019-05-03"), Some(2019));
    assert_eq!(parse_year("19"), None);
    assert_eq!(parse_number("03/12"), Some(3));
    assert_eq!(parse_number("0"), None);
    assert_eq!(parse_number("x"), None);
}
