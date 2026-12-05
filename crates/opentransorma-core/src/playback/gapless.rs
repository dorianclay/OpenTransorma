//! Encoder delay and padding in m4a files, which Symphonia's MP4 reader ignores.
//!
//! An AAC encoder adds silent "priming" frames before the music and pads the end to a
//! whole packet. Played as decoded, every m4a Song would start and end with a few
//! milliseconds of silence, and an album would never be gapless. Two places say how
//! much to drop:
//!
//! - `iTunSMPB`, a freeform iTunes tag (`moov/udta/meta/ilst/----`) written by Apple's
//!   encoders: hex fields for the delay, the padding and the real length, in samples.
//! - The audio track's edit list (`moov/trak/edts/elst`), written by ffmpeg and others:
//!   the first edit starts at the delay and lasts the real length.
//!
//! `iTunSMPB` wins when both are present: it counts samples exactly, while an edit's
//! length is in the movie's timescale, which can be coarser than the sample rate.
//!
//! MP3 needs nothing here: Symphonia reads the LAME/Xing header and trims MP3 itself,
//! as it does for Ogg Vorbis and Opus. FLAC, ALAC, WAV and AIFF have no delay to trim.

use std::io::{self, Read, Seek, SeekFrom};

/// The most of a `moov` box this reads. Real ones are kilobytes to a few megabytes
/// (embedded artwork lives elsewhere); anything bigger is not worth the memory.
const MAX_MOOV_BYTES: u64 = 64 << 20;

/// Where a track's real audio sits among the frames its decoder produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Trim {
    /// Frames to drop from the start (the encoder's priming).
    pub delay: u64,
    /// Frames of real audio after the delay; anything later is padding. `None` when
    /// the file doesn't say.
    pub length: Option<u64>,
    /// The unit of `delay` and `length`, in frames per second: the track's media
    /// timescale for an edit list, or `None` when they are already in sample frames.
    pub timescale: Option<u32>,
}

impl Trim {
    /// `delay` and `length` in frames at the decoded sample `rate`.
    pub fn in_frames(&self, rate: u32) -> (u64, Option<u64>) {
        let scale = |v: u64| match self.timescale {
            Some(ts) if ts != rate && ts > 0 => {
                (u128::from(v) * u128::from(rate) / u128::from(ts)) as u64
            }
            _ => v,
        };
        (scale(self.delay), self.length.map(scale))
    }
}

/// Reads an MP4/m4a file's gapless information, if it has any.
pub(crate) fn mp4_trim<R: Read + Seek>(reader: &mut R) -> io::Result<Option<Trim>> {
    let Some(moov) = read_moov(reader)? else {
        return Ok(None);
    };
    Ok(moov_trim(&moov))
}

/// Finds the top-level `moov` box and reads its body.
fn read_moov<R: Read + Seek>(reader: &mut R) -> io::Result<Option<Vec<u8>>> {
    let end = reader.seek(SeekFrom::End(0))?;
    let mut pos = reader.seek(SeekFrom::Start(0))?;
    while pos + 8 <= end {
        let mut header = [0u8; 8];
        reader.read_exact(&mut header)?;
        let size32 = u32::from_be_bytes(header[..4].try_into().unwrap());
        let kind: [u8; 4] = header[4..].try_into().unwrap();
        let (size, header_len) = match size32 {
            0 => (end - pos, 8),
            1 => {
                let mut large = [0u8; 8];
                reader.read_exact(&mut large)?;
                (u64::from_be_bytes(large), 16)
            }
            n => (u64::from(n), 8),
        };
        if size < header_len || pos + size > end {
            return Ok(None);
        }
        if &kind == b"moov" {
            let body_len = size - header_len;
            if body_len > MAX_MOOV_BYTES {
                return Ok(None);
            }
            let mut body = vec![0u8; body_len as usize];
            reader.read_exact(&mut body)?;
            return Ok(Some(body));
        }
        pos = reader.seek(SeekFrom::Start(pos + size))?;
    }
    Ok(None)
}

/// The child boxes of a box body, as (type, body) pairs. Stops at the first malformed
/// box.
fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        if data.len() < 8 {
            return None;
        }
        let size32 = u32::from_be_bytes(data[..4].try_into().unwrap());
        let (size, header) = match size32 {
            0 => (data.len(), 8),
            1 => {
                let large = u64::from_be_bytes(data.get(8..16)?.try_into().unwrap());
                (usize::try_from(large).ok()?, 16)
            }
            n => (n as usize, 8),
        };
        if size < header || size > data.len() {
            data = &[];
            return None;
        }
        let item = (&data[4..8], &data[header..size]);
        data = &data[size..];
        Some(item)
    })
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data).find(|(k, _)| k == kind).map(|(_, body)| body)
}

fn be_u32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn be_u64(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?))
}

fn moov_trim(moov: &[u8]) -> Option<Trim> {
    if let Some(trim) = itunes_trim(moov) {
        return Some(trim);
    }
    let movie_timescale = child(moov, b"mvhd").and_then(timescale_and_duration)?.0;
    boxes(moov)
        .filter(|(k, _)| k == b"trak")
        .find(|(_, trak)| is_audio(trak))
        .and_then(|(_, trak)| edit_trim(trak, movie_timescale))
}

/// `iTunSMPB` from `moov/udta/meta/ilst`.
fn itunes_trim(moov: &[u8]) -> Option<Trim> {
    let meta = child(child(moov, b"udta")?, b"meta")?;
    // `meta` is a full box (4 bytes of version and flags) in MP4, but not in some
    // QuickTime files; there, its first child's type follows directly.
    let meta = if meta.get(4..8) == Some(b"hdlr") {
        meta
    } else {
        meta.get(4..)?
    };
    let ilst = child(meta, b"ilst")?;
    boxes(ilst)
        .filter(|(k, _)| k == b"----")
        .find_map(|(_, item)| {
            // `name` is a full box: skip its version and flags.
            let name = child(item, b"name")?.get(4..)?;
            if name != b"iTunSMPB" {
                return None;
            }
            // `data` holds a type (4 bytes) and a locale (4 bytes), then the text.
            let text = child(item, b"data")?.get(8..)?;
            parse_itunsmpb(std::str::from_utf8(text).ok()?)
        })
}

/// Parses an `iTunSMPB` value: space-separated hex fields, of which the second is the
/// delay, the third the padding and the fourth the real length, all in samples.
pub(crate) fn parse_itunsmpb(text: &str) -> Option<Trim> {
    let mut fields = text
        .trim_matches(|c: char| c.is_whitespace() || c == '\0')
        .split_ascii_whitespace();
    fields.next()?;
    let mut hex = || u64::from_str_radix(fields.next()?, 16).ok();
    let delay = hex()?;
    let _padding = hex()?;
    let length = hex()?;
    if delay == 0 && length == 0 {
        // Present but empty: some tools write all zeros.
        return None;
    }
    Some(Trim {
        delay,
        length: (length > 0).then_some(length),
        timescale: None,
    })
}

/// A `trak` whose handler is `soun`.
fn is_audio(trak: &[u8]) -> bool {
    child(trak, b"mdia")
        .and_then(|mdia| child(mdia, b"hdlr"))
        .and_then(|hdlr| hdlr.get(8..12))
        == Some(b"soun")
}

/// The timescale and duration in an `mvhd` or `mdhd` body.
fn timescale_and_duration(body: &[u8]) -> Option<(u32, u64)> {
    match body.first()? {
        0 => Some((be_u32(body, 12)?, u64::from(be_u32(body, 16)?))),
        1 => Some((be_u32(body, 20)?, be_u64(body, 24)?)),
        _ => None,
    }
}

/// The trim the first non-empty edit implies, in the track's media timescale.
fn edit_trim(trak: &[u8], movie_timescale: u32) -> Option<Trim> {
    let elst = child(child(trak, b"edts")?, b"elst")?;
    let (media_timescale, media_duration) =
        child(child(trak, b"mdia")?, b"mdhd").and_then(timescale_and_duration)?;
    let version = *elst.first()?;
    let count = be_u32(elst, 4)? as usize;
    let entry_len = if version == 1 { 20 } else { 12 };
    let (segment, media_time) = (0..count).find_map(|i| {
        let at = 8 + i * entry_len;
        let (segment, media_time) = if version == 1 {
            (be_u64(elst, at)?, be_u64(elst, at + 8)? as i64)
        } else {
            (
                u64::from(be_u32(elst, at)?),
                i64::from(be_u32(elst, at + 4)? as i32),
            )
        };
        // -1 is an empty edit (a pause before the track starts): skip it.
        (media_time >= 0).then_some((segment, media_time as u64))
    })?;
    if media_timescale == 0 || movie_timescale == 0 {
        return None;
    }
    let length = (segment > 0).then(|| {
        let scaled = (u128::from(segment) * u128::from(media_timescale)
            + u128::from(movie_timescale) / 2)
            / u128::from(movie_timescale);
        let scaled = scaled as u64;
        // The edit's length can only be as precise as the movie's timescale; when the
        // media's own duration agrees within that, it is the exact count.
        let tolerance = u64::from(media_timescale.div_ceil(movie_timescale));
        let exact = media_duration.saturating_sub(media_time);
        if exact.abs_diff(scaled) <= tolerance {
            exact
        } else {
            scaled
        }
    });
    if media_time == 0 && length.is_none_or(|l| l >= media_duration) {
        // An edit list that changes nothing.
        return None;
    }
    Some(Trim {
        delay: media_time,
        length,
        timescale: Some(media_timescale),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A box: size, type, body.
    fn mp4_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    fn concat(parts: &[Vec<u8>]) -> Vec<u8> {
        parts.concat()
    }

    /// An `mvhd` or `mdhd` (version 0) body with this timescale and duration.
    fn header(timescale: u32, duration: u32) -> Vec<u8> {
        let mut body = vec![0u8; 12];
        body.extend_from_slice(&timescale.to_be_bytes());
        body.extend_from_slice(&duration.to_be_bytes());
        body.extend_from_slice(&[0u8; 4]);
        body
    }

    fn hdlr(handler: &[u8; 4]) -> Vec<u8> {
        let mut body = vec![0u8; 8];
        body.extend_from_slice(handler);
        body.extend_from_slice(&[0u8; 13]);
        mp4_box(b"hdlr", &body)
    }

    /// A version 0 `elst` with these (segment duration, media time) entries.
    fn elst(entries: &[(u32, i32)]) -> Vec<u8> {
        let mut body = vec![0u8; 4];
        body.extend_from_slice(&(entries.len() as u32).to_be_bytes());
        for (segment, media_time) in entries {
            body.extend_from_slice(&segment.to_be_bytes());
            body.extend_from_slice(&media_time.to_be_bytes());
            body.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        }
        mp4_box(b"elst", &body)
    }

    fn trak(handler: &[u8; 4], timescale: u32, duration: u32, edits: Option<Vec<u8>>) -> Vec<u8> {
        let mdia = mp4_box(
            b"mdia",
            &concat(&[
                mp4_box(b"mdhd", &header(timescale, duration)),
                hdlr(handler),
            ]),
        );
        let mut parts = vec![mp4_box(b"tkhd", &[0u8; 84])];
        if let Some(elst) = edits {
            parts.push(mp4_box(b"edts", &elst));
        }
        parts.push(mdia);
        mp4_box(b"trak", &concat(&parts))
    }

    fn itunsmpb(text: &str) -> Vec<u8> {
        let mean = mp4_box(b"mean", b"\0\0\0\0com.apple.iTunes");
        let name = mp4_box(b"name", b"\0\0\0\0iTunSMPB");
        let mut data = vec![0, 0, 0, 1, 0, 0, 0, 0];
        data.extend_from_slice(text.as_bytes());
        let item = mp4_box(b"----", &concat(&[mean, name, mp4_box(b"data", &data)]));
        let ilst = mp4_box(b"ilst", &item);
        let mut meta = vec![0u8; 4];
        meta.extend(hdlr(b"mdir"));
        meta.extend(ilst);
        mp4_box(b"udta", &mp4_box(b"meta", &meta))
    }

    fn file(moov_children: &[Vec<u8>]) -> Vec<u8> {
        concat(&[
            mp4_box(b"ftyp", b"M4A \0\0\0\0M4A mp42isom"),
            mp4_box(b"mdat", &[0xAA; 100]),
            mp4_box(b"moov", &concat(moov_children)),
        ])
    }

    fn trim_of(bytes: Vec<u8>) -> Option<Trim> {
        mp4_trim(&mut Cursor::new(bytes)).unwrap()
    }

    const SMPB: &str = " 00000000 00000840 000003E9 00000000000067D7 00000000 00000000";

    #[test]
    fn parses_itunsmpb() {
        assert_eq!(
            parse_itunsmpb(SMPB),
            Some(Trim {
                delay: 2112,
                length: Some(26_583),
                timescale: None
            })
        );
        assert_eq!(
            parse_itunsmpb(" 00000000 00000000 00000000 0000000000000000"),
            None
        );
        assert_eq!(parse_itunsmpb("garbage"), None);
        assert_eq!(parse_itunsmpb(""), None);
    }

    #[test]
    fn reads_itunsmpb_from_the_ilst() {
        let bytes = file(&[
            mp4_box(b"mvhd", &header(44_100, 29_696)),
            trak(b"soun", 44_100, 29_696, None),
            itunsmpb(SMPB),
        ]);
        assert_eq!(trim_of(bytes), parse_itunsmpb(SMPB));
    }

    #[test]
    fn reads_an_edit_list_in_the_media_timescale() {
        // ffmpeg's layout: 1024 frames of priming, a shortened last packet.
        let bytes = file(&[
            mp4_box(b"mvhd", &header(44_100, 26_583)),
            trak(b"soun", 44_100, 27_607, Some(elst(&[(26_583, 1024)]))),
        ]);
        assert_eq!(
            trim_of(bytes),
            Some(Trim {
                delay: 1024,
                length: Some(26_583),
                timescale: Some(44_100)
            })
        );
    }

    #[test]
    fn a_coarse_movie_timescale_defers_to_the_media_duration() {
        // 26 583 frames at 44.1 kHz are 602.789 ms; the edit says 603 ms.
        let bytes = file(&[
            mp4_box(b"mvhd", &header(1000, 603)),
            trak(b"soun", 44_100, 27_607, Some(elst(&[(603, 1024)]))),
        ]);
        assert_eq!(trim_of(bytes).unwrap().length, Some(26_583));

        // When the media is longer (unshortened padding), the edit's length is used.
        let bytes = file(&[
            mp4_box(b"mvhd", &header(1000, 603)),
            trak(b"soun", 44_100, 28_672, Some(elst(&[(603, 1024)]))),
        ]);
        assert_eq!(trim_of(bytes).unwrap().length, Some(26_592));
    }

    #[test]
    fn skips_empty_edits_and_video_tracks() {
        let bytes = file(&[
            mp4_box(b"mvhd", &header(600, 600)),
            trak(b"vide", 600, 600, Some(elst(&[(600, 100)]))),
            trak(
                b"soun",
                48_000,
                49_024,
                Some(elst(&[(30, -1), (600, 1024)])),
            ),
        ]);
        assert_eq!(
            trim_of(bytes),
            Some(Trim {
                delay: 1024,
                length: Some(48_000),
                timescale: Some(48_000)
            })
        );
    }

    #[test]
    fn prefers_itunsmpb_to_the_edit_list() {
        let bytes = file(&[
            mp4_box(b"mvhd", &header(44_100, 26_583)),
            trak(b"soun", 44_100, 29_696, Some(elst(&[(26_583, 1024)]))),
            itunsmpb(SMPB),
        ]);
        assert_eq!(trim_of(bytes).unwrap().delay, 2112);
    }

    #[test]
    fn nothing_to_trim() {
        // No edit list, no tag.
        let plain = file(&[
            mp4_box(b"mvhd", &header(44_100, 1000)),
            trak(b"soun", 44_100, 1000, None),
        ]);
        assert_eq!(trim_of(plain), None);
        // An edit list covering the whole track.
        let identity = file(&[
            mp4_box(b"mvhd", &header(44_100, 1000)),
            trak(b"soun", 44_100, 1000, Some(elst(&[(1000, 0)]))),
        ]);
        assert_eq!(trim_of(identity), None);
        // No moov at all, and truncated or nonsense input.
        assert_eq!(trim_of(mp4_box(b"ftyp", b"M4A ")), None);
        assert_eq!(
            trim_of(vec![0, 0, 0, 200, b'm', b'o', b'o', b'v', 1, 2]),
            None
        );
        assert_eq!(trim_of(Vec::new()), None);
    }

    #[test]
    fn survives_malformed_children() {
        // A child claiming to be larger than its parent.
        let mut moov = mp4_box(b"mvhd", &header(44_100, 1000));
        moov.extend_from_slice(&[0, 0, 0xFF, 0xFF, b't', b'r', b'a', b'k', 0, 0]);
        assert_eq!(trim_of(file(&[moov])), None);
    }

    #[test]
    fn scales_to_the_decoded_rate() {
        let trim = Trim {
            delay: 1024,
            length: Some(44_100),
            timescale: Some(22_050),
        };
        assert_eq!(trim.in_frames(44_100), (2048, Some(88_200)));
        assert_eq!(trim.in_frames(22_050), (1024, Some(44_100)));
        let samples = Trim {
            timescale: None,
            ..trim
        };
        assert_eq!(samples.in_frames(48_000), (1024, Some(44_100)));
    }

    #[test]
    fn reads_a_64_bit_box_size() {
        let moov_body = concat(&[
            mp4_box(b"mvhd", &header(44_100, 26_583)),
            trak(b"soun", 44_100, 27_607, Some(elst(&[(26_583, 1024)]))),
        ]);
        let mut bytes = mp4_box(b"ftyp", b"M4A ");
        bytes.extend_from_slice(&1u32.to_be_bytes());
        bytes.extend_from_slice(b"moov");
        bytes.extend_from_slice(&(moov_body.len() as u64 + 16).to_be_bytes());
        bytes.extend_from_slice(&moov_body);
        assert_eq!(trim_of(bytes).unwrap().delay, 1024);
    }
}
