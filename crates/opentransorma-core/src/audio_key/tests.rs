//! Audio keys of the generated tone fixtures (tests/fixtures/audio), before and after
//! retagging them with lofty the way taggers and Serato do. Real music is never used.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use lofty::TextEncoding;
use lofty::ape::{ApeItem, ApeTag};
use lofty::config::WriteOptions;
use lofty::id3::v1::Id3v1Tag;
use lofty::id3::v2::{
    BinaryFrame, ExtendedTextFrame, Frame, FrameId, GeneralEncapsulatedObject, Id3v2Tag,
};
use lofty::iff::wav::RiffInfoList;
use lofty::mp4::{Atom, AtomData, AtomIdent, DataType, Ilst};
use lofty::ogg::tag::VorbisComments;
use lofty::prelude::*;
use lofty::tag::ItemValue;

use super::*;
use crate::tags::tests::{flac_with_serato, m4a_with_serato, mp3_with_serato, tone};

fn key(path: &Path) -> AudioKey {
    audio_key(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn payload(path: &Path) -> Payload {
    Payload::locate(&mut File::open(path).unwrap()).unwrap()
}

fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).unwrap().len()
}

/// Serato-style DJ Data: binary blobs of `size` bytes.
fn blob(size: usize, seed: u8) -> Vec<u8> {
    (0..size)
        .map(|i| (i as u8).wrapping_mul(31) ^ seed)
        .collect()
}

/// An ID3v2 tag like Serato's: text frames, a `TXXX:SERATO_*` and GEOB DJ Data.
fn serato_id3(title: &str, geob_size: usize, seed: u8) -> Id3v2Tag {
    let mut tag = Id3v2Tag::new();
    tag.set_title(title.into());
    tag.set_artist("Someone".into());
    tag.insert(Frame::UserText(ExtendedTextFrame::new(
        TextEncoding::UTF8,
        "SERATO_PLAYCOUNT",
        seed.to_string(),
    )));
    for name in ["Serato Markers2", "Serato Overview", "Serato Analysis"] {
        let geob = GeneralEncapsulatedObject::new(
            TextEncoding::Latin1,
            Some("application/octet-stream".into()),
            None,
            Some(name.into()),
            blob(geob_size, seed),
        );
        tag.insert(Frame::Binary(BinaryFrame::new(
            FrameId::new("GEOB").unwrap(),
            geob.as_bytes(WriteOptions::default()).unwrap(),
        )));
    }
    tag
}

fn save_id3(path: &Path, tag: &Id3v2Tag) {
    tag.save_to_path(path, WriteOptions::default()).unwrap();
}

fn vorbis_with_serato(path: &Path, title: &str, padding: usize) {
    let mut tag = VorbisComments::new();
    tag.push("TITLE".into(), title.into());
    tag.push("ARTIST".into(), "One".into());
    tag.push("SERATO_MARKERS_V2".into(), "A".repeat(padding));
    tag.push("SERATO_PLAYCOUNT".into(), "7".into());
    tag.save_to_path(path, WriteOptions::default()).unwrap();
}

fn m4a_with_big_serato(path: &Path, size: usize) {
    let mut ilst = Ilst::new();
    ilst.set_title("Retagged by Serato".into());
    ilst.insert(Atom::new(
        AtomIdent::Freeform {
            mean: Cow::Borrowed("com.serato.dj"),
            name: Cow::Borrowed("markersv2"),
        },
        AtomData::Unknown {
            code: DataType::Reserved,
            data: blob(size, 3),
        },
    ));
    ilst.save_to_path(path, WriteOptions::default()).unwrap();
}

/// Every key of `paths` equals the first.
fn assert_same_key(paths: &[PathBuf]) {
    let first = key(&paths[0]);
    for path in &paths[1..] {
        assert_eq!(
            key(path),
            first,
            "{} vs {}",
            paths[0].display(),
            path.display()
        );
    }
}

#[test]
fn mp3_tag_edits_leave_the_key_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let original = tone("tone.mp3", dir.path(), "original.mp3");
    let serato = mp3_with_serato(dir.path(), "serato.mp3");

    // Serato rewrites its GEOB frames, growing the tag past its padding.
    let rewritten = tone("tone.mp3", dir.path(), "rewritten.mp3");
    save_id3(&rewritten, &serato_id3("A", 100, 1));
    let small = file_size(&rewritten);
    save_id3(&rewritten, &serato_id3("A longer title", 40_000, 2));
    assert!(file_size(&rewritten) > small + 100_000);

    // Trailing tags: ID3v1 and APEv2 after the audio.
    let trailing = tone("tone.mp3", dir.path(), "trailing.mp3");
    let mut v1 = Id3v1Tag::new();
    v1.set_title("Old school".into());
    v1.save_to_path(&trailing, WriteOptions::default()).unwrap();
    let mut ape = ApeTag::new();
    ape.insert(ApeItem::new("Title".into(), ItemValue::Text("Ape title".into())).unwrap());
    ape.insert(ApeItem::new("MP3GAIN_MINMAX".into(), ItemValue::Text("120,180".into())).unwrap());
    ape.save_to_path(&trailing, WriteOptions::default())
        .unwrap();
    assert!(file_size(&trailing) > file_size(&original) + 128);

    assert_same_key(&[original, serato, rewritten, trailing]);
}

#[test]
fn mp3_payload_skips_the_id3v2_tag_and_the_info_frame() {
    let dir = tempfile::tempdir().unwrap();
    let path = tone("tone.mp3", dir.path(), "a.mp3");
    let p = payload(&path);
    assert_eq!(p.format, b"mp3 ");
    // ffmpeg writes a 20-byte ID3v2 tag, then a LAME Info frame.
    let start = p.extents[0].0;
    assert!(start > 20, "starts at {start}");
    assert_eq!(p.extents[0].0 + p.extents[0].1, file_size(&path));
}

#[test]
fn m4a_tag_edits_leave_the_key_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    for fixture in ["tone-aac.m4a", "tone-alac.m4a"] {
        let original = tone(fixture, dir.path(), "original.m4a");
        let serato = tone(fixture, dir.path(), "serato.m4a");
        m4a_with_big_serato(&serato, 200);
        let big = tone(fixture, dir.path(), "big.m4a");
        m4a_with_big_serato(&big, 50_000);
        assert_same_key(&[original, serato, big]);
    }
    let original = tone("tone-aac.m4a", dir.path(), "original.m4a");
    let serato = m4a_with_serato(dir.path(), "serato.m4a", "Title");
    assert_same_key(&[original, serato]);
}

#[test]
fn m4a_key_survives_moving_mdat_and_rewriting_chunk_offsets() {
    let dir = tempfile::tempdir().unwrap();
    // afconvert writes `moov` before `mdat`, with a `free` atom for padding. Tags that
    // outgrow it push `mdat` along and every chunk offset is rewritten.
    let original = tone("gapless-itunes-a.m4a", dir.path(), "original.m4a");
    let retagged = tone("gapless-itunes-a.m4a", dir.path(), "retagged.m4a");
    m4a_with_big_serato(&retagged, 20_000);

    assert_ne!(
        payload(&original).extents[0].0,
        payload(&retagged).extents[0].0
    );
    assert_same_key(&[original, retagged]);
}

#[test]
fn flac_tag_edits_leave_the_key_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let original = tone("tone.flac", dir.path(), "original.flac");
    let serato = flac_with_serato(dir.path(), "serato.flac");
    let big = tone("tone.flac", dir.path(), "big.flac");
    vorbis_with_serato(&big, "Retagged", 30_000);
    assert!(file_size(&big) > file_size(&original) + 30_000);
    // ID3v2 in front of a FLAC, as some tools write.
    let id3 = tone("tone.flac", dir.path(), "id3.flac");
    let mut bytes = Vec::new();
    let tag = serato_id3("In front", 50, 4);
    tag.dump_to(&mut bytes, WriteOptions::default()).unwrap();
    bytes.extend(std::fs::read(&id3).unwrap());
    std::fs::write(&id3, bytes).unwrap();

    assert_same_key(&[original, serato, big, id3]);
}

#[test]
fn ogg_tag_edits_leave_the_key_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    for fixture in ["tone.ogg", "tone.opus"] {
        let original = tone(fixture, dir.path(), "original.ogg");
        let small = tone(fixture, dir.path(), "small.ogg");
        vorbis_with_serato(&small, "Small", 10);
        // A comment packet over several pages: every later page is renumbered.
        let big = tone(fixture, dir.path(), "big.ogg");
        vorbis_with_serato(&big, "Big", 70_000);
        assert!(file_size(&big) > file_size(&original) + 70_000);
        assert_same_key(&[original, small, big]);
    }
}

/// One Ogg page holding `body` (lacing values split it into 255-byte segments; a
/// final segment under 255 ends a packet). The CRC is left zero: it isn't checked.
fn ogg_page(serial: u32, seq: u32, flags: u8, body: &[u8], ends_packet: bool) -> Vec<u8> {
    let mut lacing = vec![255u8; body.len() / 255];
    if ends_packet {
        lacing.push((body.len() % 255) as u8);
    }
    let mut page = b"OggS\0".to_vec();
    page.push(flags);
    page.extend(0u64.to_le_bytes());
    page.extend(serial.to_le_bytes());
    page.extend(seq.to_le_bytes());
    page.extend([0; 4]);
    page.push(lacing.len() as u8);
    page.extend(lacing);
    page.extend(body);
    page
}

/// A Vorbis-like Ogg stream: three header packets (the comment one `comment_len`
/// long), then audio pages, numbered from `first_seq`. A second logical stream's pages
/// are interleaved and must be ignored.
fn ogg_file(comment_len: usize, first_seq: u32, audio: &[Vec<u8>]) -> Vec<u8> {
    let mut out = ogg_page(9, 0, 2, b"\x01vorbis-identification", true);
    out.extend(ogg_page(4, 0, 2, b"fishead\0 skeleton", true));
    let mut comment = b"\x03vorbis".to_vec();
    comment.resize(comment_len, b'c');
    out.extend(ogg_page(9, 1, 0, &comment, true));
    out.extend(ogg_page(9, 2, 0, b"\x05vorbis-setup", true));
    for (i, body) in audio.iter().enumerate() {
        out.extend(ogg_page(9, first_seq + i as u32, 0, body, true));
        out.extend(ogg_page(4, 1 + i as u32, 0, &blob(100, i as u8), true));
    }
    out
}

#[test]
fn ogg_keys_hash_audio_page_bodies_only() {
    let dir = tempfile::tempdir().unwrap();
    let audio: Vec<Vec<u8>> = (0..400).map(|i| blob(4000, i as u8)).collect();
    let a = dir.path().join("a.ogg");
    let b = dir.path().join("b.ogg");
    std::fs::write(&a, ogg_file(100, 3, &audio)).unwrap();
    std::fs::write(&b, ogg_file(200, 7, &audio)).unwrap();

    let p = payload(&a);
    assert_eq!(p.len(), 400 * 4000);
    assert_eq!(p.extents.len(), 400);
    assert_eq!(key(&a), key(&b));

    let mut changed = audio.clone();
    changed[50][10] ^= 1;
    std::fs::write(&b, ogg_file(100, 3, &changed)).unwrap();
    assert_ne!(key(&a), key(&b), "a byte in the first slice changed");
}

#[test]
fn wav_tag_edits_leave_the_key_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let original = tone("tone.wav", dir.path(), "original.wav");
    let id3 = tone("tone.wav", dir.path(), "id3.wav");
    save_id3(&id3, &serato_id3("Wav", 100, 5));
    let riff = tone("tone.wav", dir.path(), "riff.wav");
    let mut info = RiffInfoList::new();
    info.insert("INAM".into(), "Riff title".into());
    info.insert("IART".into(), "Riff artist".into());
    info.save_to_path(&riff, WriteOptions::default()).unwrap();
    save_id3(&riff, &serato_id3("Wav, again", 5000, 6));

    let p = payload(&original);
    assert_eq!(p.extents.len(), 1);
    assert_eq!(p.extents[0].1, 44100 / 2 * 4);
    assert_same_key(&[original, id3, riff]);
}

#[test]
fn aiff_tag_edits_leave_the_key_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let original = tone("tone.aiff", dir.path(), "original.aiff");
    let small = tone("tone.aiff", dir.path(), "small.aiff");
    save_id3(&small, &serato_id3("Aiff", 100, 7));
    let big = tone("tone.aiff", dir.path(), "big.aiff");
    save_id3(&big, &serato_id3("Aiff", 100, 7));
    save_id3(&big, &serato_id3("Aiff, retagged", 30_000, 8));
    assert_same_key(&[original, small, big]);
}

/// Changes one byte in the middle of the file's audio payload.
fn damage_audio(path: &Path) {
    let p = payload(path);
    let (offset, len) = p.extents[p.extents.len() / 2];
    let mut bytes = std::fs::read(path).unwrap();
    let i = (offset + len / 2) as usize;
    bytes[i] ^= 0x55;
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn changing_the_audio_changes_the_key_in_every_format() {
    let dir = tempfile::tempdir().unwrap();
    for fixture in [
        "tone.mp3",
        "tone-aac.m4a",
        "tone-alac.m4a",
        "gapless-itunes-a.m4a",
        "tone.flac",
        "tone.ogg",
        "tone.opus",
        "tone.wav",
        "tone.aiff",
    ] {
        let original = tone(fixture, dir.path(), &format!("original-{fixture}"));
        let changed = tone(fixture, dir.path(), &format!("changed-{fixture}"));
        damage_audio(&changed);
        assert_ne!(key(&original), key(&changed), "{fixture}");
    }
}

#[test]
fn different_audio_has_different_keys() {
    let dir = tempfile::tempdir().unwrap();
    let a = tone("gapless-a.mp3", dir.path(), "a.mp3");
    let b = tone("gapless-b.mp3", dir.path(), "b.mp3");
    let c = tone("tone.mp3", dir.path(), "c.mp3");
    assert_ne!(key(&a), key(&b));
    assert_ne!(key(&a), key(&c));
}

#[test]
fn the_same_audio_in_another_file_has_the_same_key() {
    let dir = tempfile::tempdir().unwrap();
    let a = tone("tone.flac", dir.path(), "a.flac");
    let b = tone("tone.flac", dir.path(), "Elsewhere/b.flac");
    assert_eq!(key(&a), key(&b));
}

/// A 16-bit stereo WAV whose `data` chunk holds `data_len` bytes of noise, with a `LIST`
/// chunk before it.
fn big_wav(path: &Path, data_len: u32) {
    let mut out = Vec::new();
    let list = b"INFOINAM\x06\x00\x00\x00Title\x00";
    let riff_len = 4 + (8 + 16) + (8 + list.len() as u32) + (8 + data_len);
    out.extend(b"RIFF");
    out.extend(riff_len.to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(44100u32.to_le_bytes());
    out.extend((44100u32 * 4).to_le_bytes());
    out.extend(4u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"LIST");
    out.extend((list.len() as u32).to_le_bytes());
    out.extend(list);
    out.extend(b"data");
    out.extend(data_len.to_le_bytes());
    let mut x = 0x1234_5678u32;
    out.extend((0..data_len).map(|_| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as u8
    }));
    std::fs::write(path, out).unwrap();
}

#[test]
fn long_payloads_are_sampled_at_four_interior_slices() {
    assert_eq!(slices(1000), [(0, 1000)]);
    assert_eq!(slices(4 * SLICE), [(0, 4 * SLICE)]);
    let len = 8 * SLICE;
    assert_eq!(
        slices(len),
        [
            (SLICE / 2, SLICE),
            (5 * SLICE / 2, SLICE),
            (9 * SLICE / 2, SLICE),
            (13 * SLICE / 2, SLICE)
        ]
    );
    for (start, n) in slices(4 * SLICE + 1) {
        assert!(start + n <= 4 * SLICE + 1);
    }

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big.wav");
    let data_len = 8 * SLICE as u32;
    big_wav(&path, data_len);
    let original = key(&path);
    let data_start = payload(&path).extents[0].0 as usize;
    let flip = |at: u64| {
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[data_start + at as usize] ^= 0xff;
        std::fs::write(&path, bytes).unwrap();
    };

    // Inside a slice: a different key.
    flip(SLICE);
    assert_ne!(key(&path), original);
    flip(SLICE);
    assert_eq!(key(&path), original);
    // Between slices: not seen. The payload length still is.
    flip(2 * SLICE);
    assert_eq!(key(&path), original);
    flip(2 * SLICE);

    save_id3(&path, &serato_id3("Big", 1000, 9));
    assert_eq!(key(&path), original);
}

#[test]
fn files_that_are_not_audio_have_no_key() {
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("a.mp3");
    std::fs::write(&text, "not audio at all").unwrap();
    assert!(matches!(
        audio_key(&text),
        Err(AudioKeyError::Unrecognised(_))
    ));

    // A WAV with an empty data chunk holds no audio.
    let empty = dir.path().join("empty.wav");
    big_wav(&empty, 0);
    assert!(matches!(
        audio_key(&empty),
        Err(AudioKeyError::Unrecognised(_))
    ));

    assert!(matches!(
        audio_key(&dir.path().join("gone.flac")),
        Err(AudioKeyError::Io(_))
    ));
}

#[test]
fn keys_round_trip_through_bytes() {
    let k = AudioKey::from_bytes([7; 16]);
    assert_eq!(AudioKey::from_slice(k.as_bytes()), Some(k));
    assert_eq!(AudioKey::from_slice(&[1, 2, 3]), None);
}
