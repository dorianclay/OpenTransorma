//! Reading MPEG files that lofty refuses but the player plays (#120).
//!
//! lofty gives up on a whole MP3 when a single ID3v2 frame is malformed: a text frame
//! with an invalid encoding byte or broken UTF-16, a `COMM`, `USLT` or `POPM` frame
//! shorter than its fixed fields, a date frame that isn't a date, a compressed or
//! encrypted frame it can't unpack, and so on ("failed to parse Mpeg file"). A trailing
//! APE tag with a wrong size stops it too. The player (Symphonia) skips what it can't
//! read and plays such files, so they would be Unimportable for no good reason.
//!
//! So when lofty refuses a file and the player decodes it as MPEG audio (MP1, MP2,
//! MP3), the file is read leniently:
//!
//! - **Audio properties** come from the player's headers: codec, sample rate,
//!   channels and duration. lofty's bit rate isn't kept anyway.
//! - **Tags**: the ID3v2 tags at the start of the file are walked by the core's own
//!   parser ([`super::fingerprint::walk_id3v2`]). Each frame is given to lofty on its
//!   own; the frames lofty accepts are put back together into a clean tag, which lofty
//!   then reads (with the ID3v1 tag at the end of the file, if any) through the same
//!   normaliser as any other MP3. A frame lofty can't parse is left out, as are the
//!   frames after a spot where the walk itself has to stop (an invalid frame ID, a
//!   frame running past its tag).
//!
//! The result's [`FileTags::read_leniently`] holds lofty's message. The write guard
//! refuses such files: lofty can't read them, so it can't write them back without
//! dropping the frames it couldn't parse.

use std::fs::File;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use lofty::config::ParseOptions;
use lofty::error::FileParseError;
use lofty::file::AudioFile;
use lofty::mpeg::MpegFile;

use super::fingerprint::{Id3Frame, walk_id3v2};
use super::{AudioProperties, FileTags, ReadError, Unimportable, UnimportableCause, native};
use crate::playback::{self, PlayerError};

/// The largest ID3v2 tag read into memory.
const MAX_TAG: u64 = 256 * 1024 * 1024;

/// Zero bytes after the clean tags, so lofty finds no audio frame and reads only Tags.
const GAP: usize = 256;

/// Reads `path` leniently if the player decodes it as MPEG audio; otherwise returns
/// lofty's refusal `why` unchanged.
pub(super) fn read(path: &Path, why: Unimportable) -> Result<FileTags, ReadError> {
    if matches!(
        why.cause,
        UnimportableCause::Empty | UnimportableCause::Protected
    ) {
        return Err(ReadError::Unimportable(why));
    }
    let info = match playback::stream_info(path) {
        Ok(info) => info,
        Err(PlayerError::Open(e)) => return Err(ReadError::from_io(e)),
        Err(_) => return Err(ReadError::Unimportable(why)),
    };
    let Some(codec) = info.mpeg_layer else {
        return Err(ReadError::Unimportable(why));
    };
    let mut file = File::open(path).map_err(ReadError::from_io)?;
    let (id3v2, id3v1) = clean_tags(&mut file).map_err(ReadError::from_io)?;
    let properties = AudioProperties {
        codec: Some(codec.to_owned()),
        sample_rate: info.sample_rate,
        bit_depth: None,
        channels: info.channels,
        duration_ms: info
            .duration
            .and_then(|d| u64::try_from(d.as_millis()).ok())
            .filter(|ms| *ms > 0),
        id3_version: None,
    };
    let mut tags = tags(&id3v2, id3v1.as_ref(), properties);
    log::debug!(
        "read {} leniently ({} Tag values): lofty refused it: {}",
        path.display(),
        tags.values.len(),
        why.detail
    );
    tags.read_leniently = Some(why.detail);
    Ok(tags)
}

/// The file's ID3v2 tags, cleaned, one after the other; and its ID3v1 tag.
fn clean_tags<R: Read + Seek>(r: &mut R) -> io::Result<(Vec<u8>, Option<[u8; 128]>)> {
    let len = r.seek(SeekFrom::End(0))?;
    let mut clean = Vec::new();
    let mut pos = 0;
    while pos + 10 <= len {
        let mut header = [0; 10];
        r.seek(SeekFrom::Start(pos))?;
        r.read_exact(&mut header)?;
        if &header[..3] != b"ID3" {
            break;
        }
        let size = synchsafe(&header[6..10]);
        if size > MAX_TAG || pos + 10 + size > len {
            break;
        }
        let mut tag = vec![0; 10 + size as usize];
        r.seek(SeekFrom::Start(pos))?;
        r.read_exact(&mut tag)?;
        clean.extend(clean_tag(&tag));
        let footer = if header[3] == 4 && header[5] & 0x10 != 0 {
            10
        } else {
            0
        };
        pos += 10 + size + footer;
    }
    let mut id3v1 = None;
    if len >= pos + 128 {
        let mut v1 = [0; 128];
        r.seek(SeekFrom::End(-128))?;
        r.read_exact(&mut v1)?;
        if v1.starts_with(b"TAG") {
            id3v1 = Some(v1);
        }
    }
    Ok((clean, id3v1))
}

/// One whole ID3v2 tag (header included) with only the frames lofty can parse, or
/// nothing if it keeps none.
fn clean_tag(tag: &[u8]) -> Vec<u8> {
    let major = tag[3];
    let flags = tag[5];
    // An ID3v2.2 tag's compression flag means nothing in it can be read.
    if !(2..=4).contains(&major) || (major == 2 && flags & 0x40 != 0) {
        return Vec::new();
    }
    // The walk undoes a v2.2 or v2.3 tag's unsynchronisation; a v2.4 tag's applies to
    // each frame, which keeps its bytes as stored. No extended header, no footer.
    let flags = if major == 4 { flags & 0x80 } else { 0 };
    let mut frames = Vec::new();
    if let Err(e) = walk_id3v2(tag, |f| frames.push(raw_frame(&f))) {
        log::debug!("an ID3v2 tag was read up to where it broke off: {e}");
    }
    let kept: Vec<u8> = frames
        .into_iter()
        .filter(|frame| {
            let ok = parses(major, flags, frame);
            if !ok {
                let id = String::from_utf8_lossy(&frame[..if major == 2 { 3 } else { 4 }]);
                log::debug!("left out an ID3v2 frame lofty can't parse: {id}");
            }
            ok
        })
        .flatten()
        .collect();
    if kept.is_empty() {
        return Vec::new();
    }
    let mut out = tag_header(major, flags, kept.len());
    out.extend(kept);
    out
}

/// A frame's header and body, as the walk found them.
fn raw_frame(f: &Id3Frame<'_>) -> Vec<u8> {
    let len = f.data.len() as u32;
    let mut out = f.id.as_bytes().to_vec();
    match f.major {
        2 => out.extend(&len.to_be_bytes()[1..]),
        3 => out.extend(len.to_be_bytes()),
        _ => out.extend(to_synchsafe(len)),
    }
    if f.major != 2 {
        out.extend(f.flags);
    }
    out.extend(f.data);
    out
}

fn tag_header(major: u8, flags: u8, size: usize) -> Vec<u8> {
    let mut out = vec![b'I', b'D', b'3', major, 0, flags];
    out.extend(to_synchsafe(size as u32));
    out
}

/// Whether lofty can parse a tag holding just `frame`.
fn parses(major: u8, flags: u8, frame: &[u8]) -> bool {
    let mut tag = tag_header(major, flags, frame.len());
    tag.extend(frame);
    tag.extend([0; GAP]);
    read_tags_only(tag).is_ok_and(|f| f.id3v2().is_some())
}

/// Has lofty read `bytes` (tags and zeros, no audio) as an MPEG file.
fn read_tags_only(bytes: Vec<u8>) -> Result<MpegFile, FileParseError> {
    let options = ParseOptions::new()
        .read_properties(false)
        .read_cover_art(false);
    MpegFile::read_from(&mut Cursor::new(bytes), options)
}

/// The Tags of the clean ID3v2 tags and the ID3v1 tag, as [`native`] reads any MP3.
fn tags(id3v2: &[u8], id3v1: Option<&[u8; 128]>, properties: AudioProperties) -> FileTags {
    let with_v1 = |v1: Option<&[u8; 128]>| {
        let mut bytes = id3v2.to_vec();
        bytes.extend([0; GAP]);
        if let Some(v1) = v1 {
            bytes.extend(v1);
        }
        read_tags_only(bytes)
    };
    if id3v2.is_empty() && id3v1.is_none() {
        return FileTags {
            properties,
            ..FileTags::default()
        };
    }
    match with_v1(id3v1).or_else(|_| with_v1(None)) {
        Ok(f) => native::mpeg_tags(&f, properties),
        Err(e) => {
            log::debug!("no Tags could be read leniently: {e}");
            FileTags {
                properties,
                ..FileTags::default()
            }
        }
    }
}

fn synchsafe(b: &[u8]) -> u64 {
    b[..4]
        .iter()
        .fold(0, |n, &byte| (n << 7) | u64::from(byte & 0x7f))
}

fn to_synchsafe(n: u32) -> [u8; 4] {
    [
        ((n >> 21) & 0x7f) as u8,
        ((n >> 14) & 0x7f) as u8,
        ((n >> 7) & 0x7f) as u8,
        (n & 0x7f) as u8,
    ]
}

#[cfg(test)]
pub(crate) mod tests;
