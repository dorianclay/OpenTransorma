//! Hand-built fixtures for the DJ Data round-trip suite.
//!
//! Every file starts from a generated sine-tone fixture (tests/fixtures/audio). DJ Data
//! is synthetic: Serato's item names with made-up payloads. ID3 tags are built byte by
//! byte here, not with lofty, so they can hold what lofty would never write (same-name
//! GEOBs, an `RVA2` with no channel data, unsynchronisation, a junk RIFF chunk); MP4 and
//! Vorbis fixtures are built with lofty, which writes those items as given.

#![allow(dead_code)]

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use lofty::config::WriteOptions;
use lofty::mp4::{Atom, AtomData, AtomIdent, DataType, Ilst};
use lofty::ogg::OggPictureStorage;
use lofty::ogg::tag::VorbisComments;
use lofty::picture::{Picture, PictureType};
use lofty::prelude::*;

/// A 1×1 PNG.
pub const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

/// The same PNG claiming to be 2×2 (a different picture for replacing the cover).
pub fn png_2x2() -> Vec<u8> {
    let mut png = PNG_1X1.to_vec();
    png[19] = 2;
    png[23] = 2;
    png
}

/// Deterministic bytes that include `FF` and `FF 00`/`FF E0` runs, which ID3
/// unsynchronisation rewrites.
pub fn payload(seed: u32, len: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_761).max(1);
    (0..len)
        .map(|i| {
            if i % 97 == 5 {
                return 0xff;
            }
            if i % 97 == 6 {
                return if i % 2 == 0 { 0x00 } else { 0xe3 };
            }
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

/// Base64 (standard alphabet, padded), with a line break every 72 characters as Serato
/// writes its MP4 `markers`/`markersv2` atoms.
pub fn base64(data: &[u8], wrap: bool) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    if !wrap {
        return out;
    }
    out.as_bytes()
        .chunks(72)
        .map(|l| std::str::from_utf8(l).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

fn tone_bytes(fixture: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/audio")
        .join(fixture);
    std::fs::read(path).unwrap()
}

/// Copies a tone fixture into `dir` as `name`.
pub fn tone(fixture: &str, dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, tone_bytes(fixture)).unwrap();
    path
}

// ---------------------------------------------------------------------------------------
// ID3v2, byte by byte

fn synchsafe(n: usize) -> [u8; 4] {
    [
        (n >> 21 & 0x7f) as u8,
        (n >> 14 & 0x7f) as u8,
        (n >> 7 & 0x7f) as u8,
        (n & 0x7f) as u8,
    ]
}

/// One ID3v2.3 or v2.4 frame with no flags.
pub fn frame(major: u8, id: &str, body: &[u8]) -> Vec<u8> {
    let mut out = id.as_bytes().to_vec();
    if major == 4 {
        out.extend(synchsafe(body.len()));
    } else {
        out.extend((body.len() as u32).to_be_bytes());
    }
    out.extend([0, 0]);
    out.extend(body);
    out
}

/// A text frame body (Latin-1 in v2.3, UTF-8 in v2.4).
pub fn text(major: u8, value: &str) -> Vec<u8> {
    let mut out = vec![if major == 4 { 3 } else { 0 }];
    out.extend(value.as_bytes());
    out
}

pub fn txxx(major: u8, description: &str, value: &str) -> Vec<u8> {
    let mut out = vec![if major == 4 { 3 } else { 0 }];
    out.extend(description.as_bytes());
    out.push(0);
    out.extend(value.as_bytes());
    out
}

pub fn geob(mime: &str, filename: &str, description: &str, data: &[u8]) -> Vec<u8> {
    let mut out = vec![0];
    for s in [mime, filename, description] {
        out.extend(s.as_bytes());
        out.push(0);
    }
    out.extend(data);
    out
}

/// Serato's `RVA2`: the identification and no channel data.
pub fn rva2_serato_gain() -> Vec<u8> {
    b"SeratoGain\0".to_vec()
}

pub fn apic_png(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0];
    out.extend(b"image/png\0");
    out.push(3); // Front cover.
    out.push(0); // Empty description.
    out.extend(data);
    out
}

/// Unsynchronises `data` (inserts `00` after every `FF` that precedes `00` or `E0`+, and
/// after a final `FF`).
fn unsync(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for (i, &b) in data.iter().enumerate() {
        out.push(b);
        if b == 0xff && data.get(i + 1).is_none_or(|&n| n == 0 || n >= 0xe0) {
            out.push(0);
        }
    }
    out
}

/// A whole ID3v2 tag: header, frames and `padding` zero bytes. With `unsynchronised`
/// (v2.3 only) the frames and padding are unsynchronised as a whole.
pub fn id3_tag(major: u8, frames: &[Vec<u8>], padding: usize, unsynchronised: bool) -> Vec<u8> {
    let mut body: Vec<u8> = frames.concat();
    body.extend(std::iter::repeat_n(0, padding));
    if unsynchronised {
        assert_eq!(major, 3);
        body = unsync(&body);
    }
    let mut out = b"ID3".to_vec();
    out.extend([major, 0, if unsynchronised { 0x80 } else { 0 }]);
    out.extend(synchsafe(body.len()));
    out.extend(body);
    out
}

/// The Serato GEOBs of an MP3, in the order Serato writes them, plus a Mixed In Key GEOB
/// with the same description as one of Serato's.
pub fn serato_geobs(mp3: bool) -> Vec<Vec<u8>> {
    let mut out = vec![
        geob(
            "application/octet-stream",
            "",
            "Serato Analysis",
            &payload(1, 2),
        ),
        geob(
            "application/octet-stream",
            "",
            "Serato Autotags",
            &payload(2, 21),
        ),
        geob(
            "application/octet-stream",
            "",
            "Serato BeatGrid",
            &payload(3, 15),
        ),
        geob(
            "application/octet-stream",
            "",
            "Serato Markers_",
            &payload(4, 318),
        ),
        geob(
            "application/octet-stream",
            "",
            "Serato Markers2",
            &payload(5, 470),
        ),
        geob(
            "application/json",
            "",
            "Serato Markers2",
            br#"{"source":"mixedinkey","cues":[1.5,32.25]}"#,
        ),
        geob(
            "application/octet-stream",
            "",
            "Serato Overview",
            &payload(6, 3842),
        ),
    ];
    if mp3 {
        out.push(geob(
            "application/octet-stream",
            "",
            "Serato Offsets_",
            &payload(7, 1200),
        ));
    }
    out
}

/// Ordinary Tags plus Serato DJ Data, as ID3 frames. Both versions carry the
/// ID3v2.4-only frames iTunes, Mp3tag and Serato also put in v2.3 tags (sort frames,
/// `TMOO`, `RVA2 SeratoGain`); in v2.3 the `RVA2` sits between two GEOBs, so its
/// position is checked too.
pub fn serato_id3_frames(major: u8, mp3: bool) -> Vec<Vec<u8>> {
    let mut frames = vec![
        frame(major, "TIT2", &text(major, "Original Title")),
        frame(major, "TPE1", &text(major, "Artist One")),
        frame(major, "TSOP", &text(major, "One, Artist")),
        frame(major, "TALB", &text(major, "An Album")),
        frame(major, "TSOA", &text(major, "Album, An")),
        frame(major, "TSOT", &text(major, "Title, Original")),
        frame(major, "TMOO", &text(major, "Calm")),
        frame(major, "TRCK", &text(major, "4/10")),
        frame(major, "TCON", &text(major, "House")),
        frame(major, "TXXX", &txxx(major, "STYLE", "Deep House")),
        frame(major, "TXXX", &txxx(major, "SERATO_PLAYCOUNT", "12")),
        frame(major, "APIC", &apic_png(PNG_1X1)),
    ];
    for (i, g) in serato_geobs(mp3).into_iter().enumerate() {
        frames.push(frame(major, "GEOB", &g));
        if major == 3 && i == 1 {
            frames.push(frame(major, "RVA2", &rva2_serato_gain()));
        }
    }
    if major == 4 {
        frames.push(frame(major, "RVA2", &rva2_serato_gain()));
    }
    frames
}

/// One ID3v2.2 frame (3-character ID, 3-byte size, no flags).
pub fn frame_v22(id: &str, body: &[u8]) -> Vec<u8> {
    assert_eq!(id.len(), 3);
    let mut out = id.as_bytes().to_vec();
    out.extend(&(body.len() as u32).to_be_bytes()[1..]);
    out.extend(body);
    out
}

/// The frames of the first ID3v2 tag in `file` (an MP3 or the ID3 chunk of a WAV or
/// AIFF file), as (ID, flags, data) in order. Not for unsynchronised tags.
pub fn id3_frames(file: &[u8]) -> Vec<(String, [u8; 2], Vec<u8>)> {
    let tag: &[u8] = if file.starts_with(b"ID3") {
        file
    } else {
        let big_endian = file.starts_with(b"FORM");
        let found = chunks(file, big_endian)
            .into_iter()
            .find(|(id, _)| id.eq_ignore_ascii_case(b"id3 "))
            .expect("an ID3 chunk");
        return id3_frames(&found.1);
    };
    let major = tag[3];
    assert_eq!(tag[5] & 0xc0, 0, "unsynchronised or extended header");
    let size = tag[6..10]
        .iter()
        .fold(0usize, |n, &b| (n << 7) | usize::from(b & 0x7f));
    let body = &tag[10..10 + size];
    let mut out = Vec::new();
    let mut pos = 0;
    while pos + 10 <= body.len() && body[pos] != 0 {
        let h = &body[pos..pos + 10];
        let len = if major == 4 {
            h[4..8]
                .iter()
                .fold(0usize, |n, &b| (n << 7) | usize::from(b & 0x7f))
        } else {
            u32::from_be_bytes([h[4], h[5], h[6], h[7]]) as usize
        };
        let id = String::from_utf8(h[..4].to_vec()).unwrap();
        out.push((id, [h[8], h[9]], body[pos + 10..pos + 10 + len].to_vec()));
        pos += 10 + len;
    }
    out
}

/// `tone.mp3` with its own (empty) ID3 tag taken off.
pub fn bare_mp3() -> Vec<u8> {
    let mp3 = tone_bytes("tone.mp3");
    if mp3.starts_with(b"ID3") {
        let size = mp3[6..10]
            .iter()
            .fold(0usize, |n, &b| (n << 7) | usize::from(b & 0x7f));
        mp3[10 + size..].to_vec()
    } else {
        mp3
    }
}

pub fn mp3_with(dir: &Path, name: &str, tag: &[u8]) -> PathBuf {
    let path = dir.join(name);
    let mut bytes = tag.to_vec();
    bytes.extend(bare_mp3());
    std::fs::write(&path, bytes).unwrap();
    path
}

/// The chunks of a RIFF or FORM file after its 12-byte header.
fn chunks(file: &[u8], big_endian: bool) -> Vec<([u8; 4], Vec<u8>)> {
    let mut out = Vec::new();
    let mut pos = 12;
    while pos + 8 <= file.len() {
        let id: [u8; 4] = file[pos..pos + 4].try_into().unwrap();
        let size_bytes: [u8; 4] = file[pos + 4..pos + 8].try_into().unwrap();
        let size = if big_endian {
            u32::from_be_bytes(size_bytes)
        } else {
            u32::from_le_bytes(size_bytes)
        } as usize;
        out.push((id, file[pos + 8..pos + 8 + size].to_vec()));
        pos += 8 + size + (size & 1);
    }
    out
}

fn chunk_file(magic: &[u8; 4], form: &[u8; 4], chunks: &[([u8; 4], Vec<u8>)], be: bool) -> Vec<u8> {
    let mut body = form.to_vec();
    for (id, data) in chunks {
        body.extend(id);
        let len = data.len() as u32;
        body.extend(if be {
            len.to_be_bytes()
        } else {
            len.to_le_bytes()
        });
        body.extend(data);
        if data.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut out = magic.to_vec();
    let len = body.len() as u32;
    out.extend(if be {
        len.to_be_bytes()
    } else {
        len.to_le_bytes()
    });
    out.extend(body);
    out
}

/// `tone.wav` with an odd-sized junk chunk before the audio and `tag` in a chunk named
/// `chunk_id` after it.
pub fn wav_with(dir: &Path, name: &str, chunk_id: &[u8; 4], tag: &[u8]) -> PathBuf {
    let wav = tone_bytes("tone.wav");
    let mut out: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    for (id, data) in chunks(&wav, false) {
        if &id == b"data" {
            out.push((*b"junk", b"odd".to_vec()));
        }
        out.push((id, data));
    }
    out.push((*chunk_id, tag.to_vec()));
    let path = dir.join(name);
    std::fs::write(&path, chunk_file(b"RIFF", b"WAVE", &out, false)).unwrap();
    path
}

/// `tone.aiff` with `tag` in an `ID3 ` chunk.
pub fn aiff_with(dir: &Path, name: &str, tag: &[u8]) -> PathBuf {
    let aiff = tone_bytes("tone.aiff");
    let mut out = chunks(&aiff, true);
    out.push((*b"ID3 ", tag.to_vec()));
    let path = dir.join(name);
    std::fs::write(&path, chunk_file(b"FORM", b"AIFF", &out, true)).unwrap();
    path
}

// ---------------------------------------------------------------------------------------
// MP4 and Vorbis Comments, with lofty

fn freeform(mean: &str, name: &str, data: AtomData) -> Atom<'static> {
    Atom::new(
        AtomIdent::Freeform {
            mean: Cow::Owned(mean.to_owned()),
            name: Cow::Owned(name.to_owned()),
        },
        data,
    )
}

/// Serato's MP4 atoms: base64 text, `markers` and `markersv2` wrapped at 72 characters,
/// and one binary atom.
pub fn m4a_with_serato(fixture: &str, dir: &Path, name: &str) -> PathBuf {
    let path = tone(fixture, dir, name);
    let mut ilst = Ilst::new();
    ilst.set_title("Original Title".into());
    ilst.set_artist("Artist One".into());
    ilst.set_album("An Album".into());
    ilst.set_genre("House".into());
    ilst.set_track(4);
    ilst.set_track_total(10);
    ilst.insert(freeform(
        "com.apple.iTunes",
        "STYLE",
        AtomData::UTF8("Deep House".into()),
    ));
    for (i, (atom, wrap, len)) in [
        ("analysisVersion", false, 2),
        ("autgain", false, 21),
        ("beatgrid", false, 15),
        ("markers", true, 318),
        ("markersv2", true, 900),
        ("overview", false, 3842),
        ("relvol", false, 12),
        ("videoassociation", false, 9),
    ]
    .into_iter()
    .enumerate()
    {
        let value = base64(&payload(10 + i as u32, len), wrap);
        ilst.insert(freeform("com.serato.dj", atom, AtomData::UTF8(value)));
    }
    ilst.insert(freeform(
        "com.serato.dj",
        "binarytest",
        AtomData::Unknown {
            code: DataType::Reserved,
            data: payload(30, 64),
        },
    ));
    ilst.insert_picture(
        Picture::unchecked(PNG_1X1.to_vec())
            .pic_type(PictureType::CoverFront)
            .mime_type(lofty::picture::MimeType::Png)
            .build(),
    );
    ilst.save_to_path(&path, WriteOptions::default()).unwrap();
    path
}

/// Serato's Vorbis Comments: upper-case keys in FLAC, lower-case in Ogg.
pub fn vorbis_with_serato(fixture: &str, dir: &Path, name: &str, upper: bool) -> PathBuf {
    let path = tone(fixture, dir, name);
    let mut tag = VorbisComments::new();
    tag.push("TITLE".into(), "Original Title".into());
    tag.push("ARTIST".into(), "Artist One".into());
    tag.push("ALBUM".into(), "An Album".into());
    tag.push("TRACKNUMBER".into(), "4".into());
    tag.push("GENRE".into(), "House".into());
    tag.push("STYLE".into(), "Deep House".into());
    for (i, key) in [
        "SERATO_ANALYSIS",
        "SERATO_AUTOGAIN",
        "SERATO_BEATGRID",
        "SERATO_MARKERS_V2",
        "SERATO_OVERVIEW",
        "SERATO_RELVOL",
        "SERATO_VIDEO_ASSOC",
    ]
    .into_iter()
    .enumerate()
    {
        let key = if upper {
            key.to_owned()
        } else {
            key.to_lowercase()
        };
        tag.push(key, base64(&payload(40 + i as u32, 300 + 100 * i), false));
    }
    tag.insert_picture(
        Picture::unchecked(PNG_1X1.to_vec())
            .pic_type(PictureType::CoverFront)
            .mime_type(lofty::picture::MimeType::Png)
            .build(),
        None,
    )
    .unwrap();
    tag.save_to_path(&path, WriteOptions::default()).unwrap();
    path
}
