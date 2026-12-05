//! Locating each format's audio payload: the bytes that hold the audio, and none of the
//! Tags, cover art or DJ Data around them.

use std::io::{self, Read, Seek, SeekFrom};

use super::{AudioKeyError, read_at};

/// A file's audio payload: the byte ranges (`offset`, `length`) that, read in order,
/// make up its audio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Payload {
    /// Four bytes naming the format, mixed into the key.
    pub format: &'static [u8],
    pub extents: Vec<(u64, u64)>,
}

/// The most an m4a's `moov` may take; it holds the sample tables, which are a few
/// hundred KiB for an hour of audio.
const MAX_MOOV: u64 = 256 * 1024 * 1024;
/// How far past the ID3v2 tag to look for the first MPEG or ADTS frame.
const SYNC_WINDOW: u64 = 256 * 1024;

fn unrecognised(why: impl Into<String>) -> AudioKeyError {
    AudioKeyError::Unrecognised(why.into())
}

impl Payload {
    pub fn len(&self) -> u64 {
        self.extents.iter().map(|&(_, n)| n).sum()
    }

    /// Finds the payload by the file's contents (not its extension).
    pub fn locate<R: Read + Seek>(r: &mut R) -> Result<Self, AudioKeyError> {
        let file_len = r.seek(SeekFrom::End(0))?;
        let head = read_upto(r, 0, 12)?;
        if head.starts_with(b"OggS") {
            return ogg(r, file_len);
        }
        if head.len() == 12 && &head[8..12] == b"WAVE" && matches!(&head[..4], b"RIFF" | b"RF64") {
            return wav(r, file_len, &head[..4] == b"RF64");
        }
        if head.len() == 12 && &head[..4] == b"FORM" && matches!(&head[8..12], b"AIFF" | b"AIFC") {
            return aiff(r, file_len);
        }
        if head.len() >= 8 && &head[4..8] == b"ftyp" {
            return mp4(r, file_len);
        }
        // MP3, ADTS and (rarely) FLAC may start with ID3v2 tags.
        let mut start = 0;
        while read_upto(r, start, 3)? == b"ID3" {
            start += id3v2_len(r, start)?;
        }
        if read_upto(r, start, 4)? == b"fLaC" {
            return flac(r, start, file_len);
        }
        mpeg(r, start, file_len)
    }

    /// Feeds `n` bytes of the payload, starting `start` bytes into it, to `sink`.
    pub fn read_into<R: Read + Seek>(
        &self,
        r: &mut R,
        start: u64,
        n: u64,
        sink: &mut dyn FnMut(&[u8]),
    ) -> io::Result<()> {
        let end = start + n;
        let mut buf = vec![0; 64 * 1024];
        let mut base = 0;
        for &(offset, len) in &self.extents {
            let (lo, hi) = (start.max(base), end.min(base + len));
            if lo < hi {
                r.seek(SeekFrom::Start(offset + (lo - base)))?;
                let mut left = hi - lo;
                while left > 0 {
                    let chunk = left.min(buf.len() as u64) as usize;
                    r.read_exact(&mut buf[..chunk])?;
                    sink(&buf[..chunk]);
                    left -= chunk as u64;
                }
            }
            base += len;
            if base >= end {
                break;
            }
        }
        Ok(())
    }
}

/// Reads up to `n` bytes at `offset`; fewer at the end of the file.
fn read_upto<R: Read + Seek>(r: &mut R, offset: u64, n: usize) -> io::Result<Vec<u8>> {
    r.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::with_capacity(n);
    r.take(n as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

fn read_exact_at<R: Read + Seek>(
    r: &mut R,
    offset: u64,
    n: usize,
) -> Result<Vec<u8>, AudioKeyError> {
    let mut buf = Vec::new();
    match read_at(r, offset, n, &mut buf) {
        Ok(()) => Ok(buf),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
            Err(unrecognised("the file ends in the middle of a header"))
        }
        Err(e) => Err(e.into()),
    }
}

fn u16_be(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}
fn u24_be(b: &[u8]) -> u32 {
    u32::from_be_bytes([0, b[0], b[1], b[2]])
}
fn u32_be(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}
fn u32_le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}
fn u64_be(b: &[u8]) -> u64 {
    u64::from_be_bytes(b[..8].try_into().unwrap())
}
fn u64_le(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}
fn synchsafe(b: &[u8]) -> u64 {
    b[..4]
        .iter()
        .fold(0, |n, &byte| (n << 7) | u64::from(byte & 0x7f))
}

/// The length of the ID3v2 tag at `offset`, header (and footer) included.
fn id3v2_len<R: Read + Seek>(r: &mut R, offset: u64) -> Result<u64, AudioKeyError> {
    let h = read_exact_at(r, offset, 10)?;
    let footer = if h[5] & 0x10 != 0 { 10 } else { 0 };
    Ok(10 + synchsafe(&h[6..10]) + footer)
}

/// Where the audio ends once tags appended to the file are taken off: ID3v1, APEv2,
/// Lyrics3 (v1 and v2) and an appended ID3v2 tag, in any order.
fn trailing_tags_start<R: Read + Seek>(r: &mut R, start: u64, mut end: u64) -> io::Result<u64> {
    loop {
        let room = end.saturating_sub(start);
        let tail = read_upto(r, end - room.min(32), room.min(32) as usize)?;
        let ends_with = |magic: &[u8], at_from_end: usize| {
            tail.len() >= at_from_end && tail[tail.len() - at_from_end..].starts_with(magic)
        };
        let cut = if room >= 128 && read_upto(r, end - 128, 3)? == b"TAG" {
            128
        } else if ends_with(b"APETAGEX", 32) {
            let footer = &tail[tail.len() - 32..];
            let size = u64::from(u32_le(&footer[12..16]));
            let has_header = u32_le(&footer[20..24]) & 0x8000_0000 != 0;
            size + if has_header { 32 } else { 0 }
        } else if ends_with(b"LYRICS200", 9) && room >= 15 {
            let digits = read_upto(r, end - 15, 6)?;
            match std::str::from_utf8(&digits)
                .ok()
                .and_then(|d| d.parse::<u64>().ok())
            {
                Some(size) => size + 15,
                None => 0,
            }
        } else if ends_with(b"LYRICSEND", 9) {
            let look = room.min(5100 + 9);
            let window = read_upto(r, end - look, look as usize)?;
            match window.windows(11).rposition(|w| w == b"LYRICSBEGIN") {
                Some(i) => look - i as u64,
                None => 0,
            }
        } else if ends_with(b"3DI", 10) {
            let footer = &tail[tail.len() - 10..];
            synchsafe(&footer[6..10]) + 20
        } else {
            0
        };
        if cut == 0 || cut > room {
            return Ok(end);
        }
        end -= cut;
    }
}

/// An MPEG audio (MP3) or ADTS (AAC) frame header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frame {
    /// `len` bytes, with the Xing/Info tag (if any) at `side_info_end`.
    Mpeg {
        len: u64,
        side_info_end: usize,
    },
    Adts {
        len: u64,
    },
}

impl Frame {
    fn len(self) -> u64 {
        match self {
            Self::Mpeg { len, .. } | Self::Adts { len } => len,
        }
    }

    fn same_kind(self, other: Self) -> bool {
        matches!(
            (self, other),
            (Self::Mpeg { .. }, Self::Mpeg { .. }) | (Self::Adts { .. }, Self::Adts { .. })
        )
    }

    fn parse(h: &[u8]) -> Option<Self> {
        if h.len() < 4 || h[0] != 0xff || h[1] & 0xe0 != 0xe0 {
            return None;
        }
        let layer = (h[1] >> 1) & 3;
        if layer == 0 {
            // ADTS: a 12-bit sync, then layer 0.
            if h.len() < 6 || h[1] & 0xf0 != 0xf0 {
                return None;
            }
            let len = (u64::from(h[3] & 3) << 11) | (u64::from(h[4]) << 3) | u64::from(h[5] >> 5);
            return (len >= 7).then_some(Self::Adts { len });
        }
        let version = (h[1] >> 3) & 3; // 0 = 2.5, 2 = 2, 3 = 1
        let bitrate_index = usize::from(h[2] >> 4);
        let rate_index = usize::from((h[2] >> 2) & 3);
        if version == 1 || bitrate_index == 0 || bitrate_index == 15 || rate_index == 3 {
            return None;
        }
        const V1: [[u64; 15]; 3] = [
            [
                0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
            ],
            [
                0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384,
            ],
            [
                0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448,
            ],
        ];
        const V2: [[u64; 15]; 2] = [
            [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
            [
                0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256,
            ],
        ];
        // layer: 1 = III, 2 = II, 3 = I.
        let kbps = if version == 3 {
            V1[usize::from(layer - 1)][bitrate_index]
        } else {
            V2[usize::from(layer == 3)][bitrate_index]
        };
        let rate = [
            [11025, 12000, 8000],
            [0; 3],
            [22050, 24000, 16000],
            [44100, 48000, 32000],
        ][usize::from(version)][rate_index];
        let padding = u64::from((h[2] >> 1) & 1);
        let bps = kbps * 1000;
        let len = match layer {
            3 => (12 * bps / rate + padding) * 4,
            1 if version != 3 => 72 * bps / rate + padding,
            _ => 144 * bps / rate + padding,
        };
        let mono = h[3] >> 6 == 3;
        let side_info = match (version == 3, mono) {
            (true, false) => 32,
            (true, true) | (false, false) => 17,
            (false, true) => 9,
        };
        Some(Self::Mpeg {
            len,
            side_info_end: 4 + side_info,
        })
    }
}

/// MP3 or ADTS: the frames after the ID3v2 tags and before the trailing tags, without
/// a leading Xing/Info/VBRI frame (its LAME tag is rewritten by some tools).
fn mpeg<R: Read + Seek>(r: &mut R, start: u64, file_len: u64) -> Result<Payload, AudioKeyError> {
    let end = trailing_tags_start(r, start, file_len)?;
    let room = end.saturating_sub(start);
    let window = read_upto(r, start, room.min(SYNC_WINDOW) as usize)?;
    // The first frame header followed by another of the same kind (or by the end).
    let mut found = None;
    for i in 0..window.len() {
        let Some(frame) = Frame::parse(&window[i..]) else {
            continue;
        };
        let next = i as u64 + frame.len();
        if next >= room
            || Frame::parse(&read_upto(r, start + next, 6)?).is_some_and(|n| n.same_kind(frame))
        {
            found = Some((i, frame));
            break;
        }
    }
    let Some((i, frame)) = found else {
        return Err(unrecognised("no MPEG audio frames found"));
    };
    let first = start + i as u64;
    let (format, audio_start): (&'static [u8], u64) = match frame {
        Frame::Adts { .. } => (b"aac ", first),
        Frame::Mpeg { len, side_info_end } => {
            let body = read_upto(r, first, side_info_end + 4)?;
            let xing = body.len() >= side_info_end + 4
                && matches!(&body[side_info_end..side_info_end + 4], b"Xing" | b"Info");
            let vbri = read_upto(r, first + 36, 4)? == b"VBRI";
            (b"mp3 ", if xing || vbri { first + len } else { first })
        }
    };
    Ok(Payload {
        format,
        extents: vec![(audio_start, end.saturating_sub(audio_start))],
    })
}

/// FLAC: everything after the last metadata block, minus any trailing tags.
fn flac<R: Read + Seek>(r: &mut R, start: u64, file_len: u64) -> Result<Payload, AudioKeyError> {
    let mut pos = start + 4;
    loop {
        let h = read_exact_at(r, pos, 4)?;
        pos += 4 + u64::from(u24_be(&h[1..4]));
        if h[0] & 0x80 != 0 {
            break;
        }
        if pos >= file_len {
            return Err(unrecognised("FLAC metadata runs past the end of the file"));
        }
    }
    let end = trailing_tags_start(r, pos, file_len)?;
    Ok(Payload {
        format: b"flac",
        extents: vec![(pos, end.saturating_sub(pos))],
    })
}

/// WAV (RIFF or RF64): the body of the `data` chunk, wherever it is.
fn wav<R: Read + Seek>(r: &mut R, file_len: u64, rf64: bool) -> Result<Payload, AudioKeyError> {
    let mut pos = 12;
    let mut ds64_data = None;
    while pos + 8 <= file_len {
        let h = read_exact_at(r, pos, 8)?;
        let size = u32_le(&h[4..8]);
        let body = pos + 8;
        match &h[..4] {
            b"ds64" => ds64_data = Some(u64_le(&read_exact_at(r, body + 8, 8)?)),
            b"data" => {
                let len = match (rf64, size, ds64_data) {
                    (true, u32::MAX, Some(len)) => len,
                    _ => u64::from(size),
                };
                return Ok(Payload {
                    format: b"wav ",
                    extents: vec![(body, len.min(file_len - body))],
                });
            }
            _ => {}
        }
        pos = body + u64::from(size) + u64::from(size & 1);
    }
    Err(unrecognised("no WAV data chunk"))
}

/// AIFF or AIFC: the `SSND` samples, after its offset.
fn aiff<R: Read + Seek>(r: &mut R, file_len: u64) -> Result<Payload, AudioKeyError> {
    let mut pos = 12;
    while pos + 8 <= file_len {
        let h = read_exact_at(r, pos, 8)?;
        let size = u64::from(u32_be(&h[4..8]));
        let body = pos + 8;
        if &h[..4] == b"SSND" {
            let offset = u64::from(u32_be(&read_exact_at(r, body, 8)?));
            let start = (body + 8 + offset).min(file_len);
            let len = size.saturating_sub(8 + offset).min(file_len - start);
            return Ok(Payload {
                format: b"aiff",
                extents: vec![(start, len)],
            });
        }
        pos = body + size + (size & 1);
    }
    Err(unrecognised("no AIFF SSND chunk"))
}

/// The atoms in `buf`, as (type, body). Stops at the first malformed one.
fn atoms(buf: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= buf.len() {
        let size32 = u32_be(&buf[pos..]) as usize;
        let kind: [u8; 4] = buf[pos + 4..pos + 8].try_into().unwrap();
        let (header, size) = match size32 {
            0 => (8, buf.len() - pos),
            1 if pos + 16 <= buf.len() => (16, u64_be(&buf[pos + 8..]) as usize),
            _ => (8, size32),
        };
        if size < header || pos.saturating_add(size) > buf.len() {
            break;
        }
        out.push((kind, &buf[pos + header..pos + size]));
        pos += size;
    }
    out
}

fn child<'a>(buf: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    atoms(buf)
        .into_iter()
        .find(|(k, _)| k == kind)
        .map(|(_, b)| b)
}

/// m4a/mp4: the audio track's samples, in order, located through its sample tables
/// (`stsz`, `stsc`, `stco`/`co64`). Retagging rewrites the chunk offsets when it moves
/// `mdat`, but they still point at the same samples. Files whose sample tables are
/// empty (fragmented MP4) fall back to the bodies of their `mdat` atoms.
fn mp4<R: Read + Seek>(r: &mut R, file_len: u64) -> Result<Payload, AudioKeyError> {
    let mut pos = 0;
    let mut moov = None;
    let mut mdats = Vec::new();
    while pos + 8 <= file_len {
        let h = read_exact_at(r, pos, 8)?;
        let (header, size) = match u32_be(&h) {
            0 => (8, file_len - pos),
            1 => (16, u64_be(&read_exact_at(r, pos + 8, 8)?)),
            n => (8, u64::from(n)),
        };
        if size < header {
            return Err(unrecognised("a damaged MP4 atom"));
        }
        let body_len = size.min(file_len - pos) - header;
        match &h[4..8] {
            b"moov" if moov.is_none() => {
                if body_len > MAX_MOOV {
                    return Err(unrecognised("the MP4 moov atom is too large"));
                }
                moov = Some(read_exact_at(r, pos + header, body_len as usize)?);
            }
            b"mdat" => mdats.push((pos + header, body_len)),
            _ => {}
        }
        pos += size;
    }
    let moov = moov.ok_or_else(|| unrecognised("no MP4 moov atom"))?;
    let extents = match audio_samples(&moov)? {
        Some(extents) if !extents.is_empty() => extents,
        _ => mdats,
    };
    if extents.iter().any(|&(o, n)| o.saturating_add(n) > file_len) {
        return Err(unrecognised("MP4 samples lie past the end of the file"));
    }
    Ok(Payload {
        format: b"mp4 ",
        extents,
    })
}

/// The sample extents of the first sound track, merged where contiguous. `None` if
/// there is no sound track with sample tables.
fn audio_samples(moov: &[u8]) -> Result<Option<Vec<(u64, u64)>>, AudioKeyError> {
    let damaged = || unrecognised("damaged MP4 sample tables");
    let Some(stbl) = atoms(moov)
        .into_iter()
        .filter(|(k, _)| k == b"trak")
        .filter_map(|(_, trak)| child(trak, b"mdia"))
        .filter(|mdia| child(mdia, b"hdlr").is_some_and(|h| h.get(8..12) == Some(b"soun")))
        .find_map(|mdia| child(child(mdia, b"minf")?, b"stbl"))
    else {
        return Ok(None);
    };
    let (Some(stsz), Some(stsc)) = (child(stbl, b"stsz"), child(stbl, b"stsc")) else {
        return Ok(None);
    };
    let offsets: Vec<u64> = if let Some(stco) = child(stbl, b"stco") {
        let n = u32_be(stco.get(4..8).ok_or_else(damaged)?) as usize;
        let table = stco.get(8..8 + n * 4).ok_or_else(damaged)?;
        table
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u64::from(u32_be(c)))
            .collect()
    } else if let Some(co64) = child(stbl, b"co64") {
        let n = u32_be(co64.get(4..8).ok_or_else(damaged)?) as usize;
        let table = co64.get(8..8 + n * 8).ok_or_else(damaged)?;
        table.as_chunks::<8>().0.iter().map(|c| u64_be(c)).collect()
    } else {
        return Ok(None);
    };

    let fixed = u64::from(u32_be(stsz.get(4..8).ok_or_else(damaged)?));
    let count = u32_be(stsz.get(8..12).ok_or_else(damaged)?) as usize;
    let sizes = if fixed == 0 {
        Some(stsz.get(12..12 + count * 4).ok_or_else(damaged)?)
    } else {
        None
    };
    let sample_size = |i: usize| match sizes {
        Some(table) => u64::from(u32_be(&table[i * 4..])),
        None => fixed,
    };

    let entries = u32_be(stsc.get(4..8).ok_or_else(damaged)?) as usize;
    let stsc = stsc.get(8..8 + entries * 12).ok_or_else(damaged)?;
    // (first chunk, samples per chunk), 1-based chunks.
    let runs: Vec<(usize, usize)> = stsc
        .as_chunks::<12>()
        .0
        .iter()
        .map(|e| (u32_be(e) as usize, u32_be(&e[4..]) as usize))
        .collect();

    let mut extents: Vec<(u64, u64)> = Vec::new();
    let mut sample = 0;
    let mut run = 0;
    for (chunk, &offset) in offsets.iter().enumerate() {
        if sample >= count {
            break;
        }
        while run + 1 < runs.len() && runs[run + 1].0 <= chunk + 1 {
            run += 1;
        }
        let per_chunk = runs.get(run).ok_or_else(damaged)?.1;
        let last = (sample + per_chunk).min(count);
        let len: u64 = (sample..last).map(sample_size).sum();
        sample = last;
        match extents.last_mut() {
            Some((o, n)) if *o + *n == offset => *n += len,
            _ if len > 0 => extents.push((offset, len)),
            _ => {}
        }
    }
    Ok(Some(extents))
}

/// Ogg (Vorbis, Opus, FLAC): the bodies of the audio stream's pages after its header
/// packets. Page headers are left out: a retag that resizes the comment packet
/// renumbers every later page and so changes their CRCs, but not their bodies.
fn ogg<R: Read + Seek>(r: &mut R, file_len: u64) -> Result<Payload, AudioKeyError> {
    r.seek(SeekFrom::Start(0))?;
    let mut pos = 0;
    // The audio stream's serial number, and how many header packets are left.
    let mut stream: Option<(u32, usize)> = None;
    let mut extents: Vec<(u64, u64)> = Vec::new();
    let mut header = [0u8; 27];
    let mut lacing = [0u8; 255];
    while pos + 27 <= file_len {
        r.read_exact(&mut header)?;
        if &header[..4] != b"OggS" {
            return Err(unrecognised("a damaged Ogg page"));
        }
        let segments = usize::from(header[26]);
        r.read_exact(&mut lacing[..segments])?;
        let lacing = &lacing[..segments];
        let body = pos + 27 + segments as u64;
        let body_len = lacing.iter().map(|&l| u64::from(l)).sum::<u64>();
        let body_len = body_len.min(file_len.saturating_sub(body));
        let serial = u32_le(&header[14..18]);
        let bos = header[5] & 2 != 0;
        let mut consumed = false;
        match stream {
            None if bos => {
                let mut first = vec![0; body_len.min(16) as usize];
                r.read_exact(&mut first)?;
                r.seek_relative(body_len as i64 - first.len() as i64)?;
                consumed = true;
                let headers = if first.starts_with(b"\x01vorbis") {
                    Some(3)
                } else if first.starts_with(b"OpusHead") {
                    Some(2)
                } else if first.starts_with(b"\x7fFLAC") && first.len() >= 9 {
                    Some(1 + usize::from(u16_be(&first[7..9])))
                } else {
                    None
                };
                if let Some(headers) = headers {
                    let done = lacing.iter().filter(|&&l| l < 255).count();
                    stream = Some((serial, headers.saturating_sub(done)));
                }
            }
            Some((s, ref mut left)) if s == serial => {
                if *left == 0 {
                    if body_len > 0 {
                        extents.push((body, body_len));
                    }
                } else {
                    let done = lacing.iter().filter(|&&l| l < 255).count();
                    *left = left.saturating_sub(done);
                }
            }
            _ => {}
        }
        if !consumed {
            r.seek_relative(body_len as i64)?;
        }
        pos = body + body_len;
    }
    if stream.is_none() {
        return Err(unrecognised(
            "no Vorbis, Opus or FLAC stream in this Ogg file",
        ));
    }
    Ok(Payload {
        format: b"ogg ",
        extents,
    })
}
