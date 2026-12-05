//! The DJ Data fingerprint: what the Tag write guard compares before and after a write
//! (docs/spec/tag-editing.md, "Saving").
//!
//! The fingerprint is the ordered list of every DJ Data item in a file, each as
//! (frame ID, description, MIME type, SHA-256 of the item's bytes). Which items count as
//! DJ Data comes from [`super::dj_data`].
//!
//! It is read by a small parser of its own, **not** by lofty, so a lofty bug can't hide
//! itself: lofty merges fully identical ID3 frames as it reads, for example, and a
//! fingerprint read through lofty would never see the frame it loses. The parser walks:
//!
//! - ID3v2 tags at the start of the file (MP3, AAC, and FLAC files that carry one) and
//!   in the `id3 `/`ID3 ` chunk of WAV and AIFF files: `GEOB` frames whose description
//!   starts with `Serato` (Serato's own and same-name ones from other tools), `RVA2`
//!   `SeratoGain` and `TXXX` frames named `SERATO_*`;
//! - MP4 `moov/udta/meta/ilst` freeform `----` atoms under `com.serato.dj`;
//! - Vorbis Comments (FLAC, Ogg Vorbis, Opus, Speex) named `SERATO_*`/`serato_*`.
//!
//! An ID3 item's bytes are its frame body with unsynchronisation removed (so a writer
//! that changes only the unsynchronisation scheme doesn't count as a change); an MP4
//! item's are its `data` boxes; a Vorbis item's are its value. A compressed or encrypted
//! ID3 frame can't be looked into, so every compressed or encrypted `GEOB`, `RVA2` and
//! `TXXX` counts as DJ Data, compared by its raw bytes.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use sha2::{Digest, Sha256};

use super::dj_data::{is_dj_geob_description, is_dj_mp4_mean, is_dj_rva2, is_dj_text_key};

/// One DJ Data item: an ID3 frame, an MP4 freeform atom or a Vorbis Comment.
#[derive(Clone, PartialEq, Eq)]
pub struct DjItem {
    /// The ID3 frame ID (`GEOB`, `RVA2`, `TXXX`), `----` for an MP4 freeform atom, or
    /// `VORBIS` for a Vorbis Comment.
    pub id: String,
    /// The GEOB/TXXX description or RVA2 identification, the MP4 atom's name, or the
    /// Vorbis Comment's key, exactly as stored (case included).
    pub description: String,
    /// The GEOB's MIME type.
    pub mime: Option<String>,
    /// SHA-256 of the item's bytes.
    pub sha256: [u8; 32],
}

impl std::fmt::Debug for DjItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {:?}", self.id, self.description)?;
        if let Some(mime) = &self.mime {
            write!(f, " ({mime})")?;
        }
        write!(f, " sha256:")?;
        for b in &self.sha256[..6] {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

/// Every DJ Data item of one file, in file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DjFingerprint {
    pub items: Vec<DjItem>,
}

impl DjFingerprint {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// A short account of how `after` differs from `self`, for error messages.
    pub fn describe_difference(&self, after: &DjFingerprint) -> String {
        // Multiset difference, so a lost duplicate shows.
        let mut gained: Vec<&DjItem> = after.items.iter().collect();
        let mut lost = Vec::new();
        for item in &self.items {
            match gained.iter().position(|g| *g == item) {
                Some(i) => {
                    gained.remove(i);
                }
                None => lost.push(item),
            }
        }
        if lost.is_empty() && gained.is_empty() {
            format!(
                "the DJ Data items changed order ({} items)",
                self.items.len()
            )
        } else {
            format!("DJ Data lost: {lost:?}; DJ Data new or changed: {gained:?}")
        }
    }
}

/// Why a file's DJ Data couldn't be read.
#[derive(Debug, thiserror::Error)]
pub enum FingerprintError {
    #[error(transparent)]
    Io(#[from] io::Error),
    /// The container is damaged or not one the parser knows, so its DJ Data can't be
    /// checked.
    #[error("can't read the file's DJ Data: {0}")]
    Unreadable(String),
}

fn unreadable(why: impl Into<String>) -> FingerprintError {
    FingerprintError::Unreadable(why.into())
}

/// What [`scan`] found: the fingerprint, and the ID of the RIFF chunk that holds the
/// ID3 tag (`id3 ` or `ID3 `), which a WAV write keeps.
#[derive(Debug, Default)]
pub(crate) struct Scan {
    pub fingerprint: DjFingerprint,
    pub id3_chunk_id: Option<[u8; 4]>,
}

/// The largest tag, `moov` box or Ogg comment packet read into memory.
const MAX_BLOCK: u64 = 256 * 1024 * 1024;

/// Reads the DJ Data fingerprint of the local file at `path`.
pub fn dj_fingerprint(path: &Path) -> Result<DjFingerprint, FingerprintError> {
    Ok(scan(path)?.fingerprint)
}

pub(crate) fn scan(path: &Path) -> Result<Scan, FingerprintError> {
    let mut r = BufReader::with_capacity(64 * 1024, File::open(path)?);
    let file_len = r.seek(SeekFrom::End(0))?;
    let head = read_upto(&mut r, 0, 12)?;
    let mut out = Scan::default();
    if head.starts_with(b"OggS") {
        ogg(&mut r, &mut out)?;
    } else if head.len() == 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        chunks(&mut r, file_len, false, &mut out)?;
    } else if head.len() == 12 && &head[..4] == b"FORM" && matches!(&head[8..12], b"AIFF" | b"AIFC")
    {
        chunks(&mut r, file_len, true, &mut out)?;
    } else if head.len() >= 8 && &head[4..8] == b"ftyp" {
        mp4(&mut r, file_len, &mut out)?;
    } else {
        // MP3, AAC and (rarely) FLAC may start with one or more ID3v2 tags.
        let mut start = 0;
        while read_upto(&mut r, start, 3)? == b"ID3" {
            let header = read_exact_at(&mut r, start, 10)?;
            let footer = if header[5] & 0x10 != 0 { 10 } else { 0 };
            let len = 10 + synchsafe(&header[6..10]) + footer;
            if len > MAX_BLOCK || start + len > file_len {
                return Err(unreadable("an ID3v2 tag runs past the end of the file"));
            }
            let tag = read_exact_at(&mut r, start, len as usize)?;
            id3v2(&tag, &mut out.fingerprint)?;
            start += len;
        }
        if read_upto(&mut r, start, 4)? == b"fLaC" {
            flac(&mut r, start + 4, &mut out)?;
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------
// ID3v2

fn synchsafe(b: &[u8]) -> u64 {
    b[..4]
        .iter()
        .fold(0, |n, &byte| (n << 7) | u64::from(byte & 0x7f))
}

/// Undoes ID3 unsynchronisation (`FF 00` → `FF`).
fn deunsync(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        out.push(data[i]);
        if data[i] == 0xff && data.get(i + 1) == Some(&0) {
            i += 1;
        }
        i += 1;
    }
    out
}

/// Parses one whole ID3v2 tag (header included) and adds its DJ Data items.
fn id3v2(tag: &[u8], fp: &mut DjFingerprint) -> Result<(), FingerprintError> {
    walk_id3v2(tag, |f| {
        frame(f.id, f.major, f.flags[1], f.tag_unsync, f.data, fp);
    })
}

/// One frame of an ID3v2 tag, as stored.
pub(crate) struct Id3Frame<'a> {
    /// The tag's major version (2, 3 or 4).
    pub major: u8,
    pub id: &'a str,
    /// The two flag bytes (`[0, 0]` in ID3v2.2, which has none).
    pub flags: [u8; 2],
    /// Everything after the frame header, with the tag's unsynchronisation (v2.2, v2.3)
    /// removed.
    pub data: &'a [u8],
    /// Whether the whole tag is unsynchronised.
    pub tag_unsync: bool,
    /// Where the frame header starts, counted from the start of the tag. In a v2.2 or
    /// v2.3 tag that is unsynchronised as a whole, it counts the bytes after
    /// unsynchronisation was removed.
    pub header_at: usize,
}

/// Calls `visit` with every frame of one whole ID3v2 tag (header included), in order.
pub(crate) fn walk_id3v2(
    tag: &[u8],
    mut visit: impl FnMut(Id3Frame<'_>),
) -> Result<(), FingerprintError> {
    if tag.len() < 10 || &tag[..3] != b"ID3" {
        return Err(unreadable("not an ID3v2 tag"));
    }
    let major = tag[3];
    let flags = tag[5];
    let size = synchsafe(&tag[6..10]) as usize;
    let body = tag
        .get(10..10 + size)
        .ok_or_else(|| unreadable("an ID3v2 tag is shorter than its header says"))?;
    let tag_unsync = flags & 0x80 != 0;
    // ID3v2.2 and v2.3 unsynchronise the whole tag; v2.4 unsynchronises each frame.
    let body: Vec<u8> = if tag_unsync && major < 4 {
        deunsync(body)
    } else {
        body.to_vec()
    };
    let mut pos = 0;
    if flags & 0x40 != 0 && major >= 3 {
        let ext = body
            .get(..4)
            .ok_or_else(|| unreadable("truncated ID3v2 extended header"))?;
        pos = if major == 3 {
            4 + u32::from_be_bytes([ext[0], ext[1], ext[2], ext[3]]) as usize
        } else {
            synchsafe(ext) as usize
        };
    }
    let (id_len, header_len) = if major == 2 { (3, 6) } else { (4, 10) };
    while pos + header_len <= body.len() {
        let h = &body[pos..pos + header_len];
        if h[0] == 0 {
            break; // Padding.
        }
        let id = &h[..id_len];
        if !id
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return Err(unreadable("an ID3v2 frame has an invalid ID"));
        }
        let len = match major {
            2 => u32::from_be_bytes([0, h[3], h[4], h[5]]) as usize,
            3 => u32::from_be_bytes([h[4], h[5], h[6], h[7]]) as usize,
            _ => synchsafe(&h[4..8]) as usize,
        };
        let frame_flags = if major == 2 { [0, 0] } else { [h[8], h[9]] };
        let header_at = 10 + pos;
        pos += header_len;
        let data = body
            .get(pos..pos + len)
            .ok_or_else(|| unreadable("an ID3v2 frame runs past the end of its tag"))?;
        pos += len;
        visit(Id3Frame {
            major,
            id: std::str::from_utf8(id).expect("checked to be ASCII"),
            flags: frame_flags,
            data,
            tag_unsync,
            header_at,
        });
    }
    Ok(())
}

/// The first ID3v2 tag of a file, the one lofty reads and writes: at the start of an
/// MP3 or AAC file, or in the first `id3 `/`ID3 ` chunk of a WAV or AIFF file. Returns
/// where the tag starts in the file, and the whole tag.
pub(crate) fn first_id3v2<R: Read + Seek>(
    r: &mut R,
) -> Result<Option<(u64, Vec<u8>)>, FingerprintError> {
    let file_len = r.seek(SeekFrom::End(0))?;
    let head = read_upto(r, 0, 12)?;
    let wav = head.len() == 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WAVE";
    let aiff =
        head.len() == 12 && &head[..4] == b"FORM" && matches!(&head[8..12], b"AIFF" | b"AIFC");
    if wav || aiff {
        let mut pos = 12;
        while pos + 8 <= file_len {
            let h = read_exact_at(r, pos, 8)?;
            let size_bytes = [h[4], h[5], h[6], h[7]];
            let size = u64::from(if aiff {
                u32::from_be_bytes(size_bytes)
            } else {
                u32::from_le_bytes(size_bytes)
            });
            if h[..4].eq_ignore_ascii_case(b"id3 ") {
                if size > MAX_BLOCK || pos + 8 + size > file_len {
                    return Err(unreadable("the ID3 chunk runs past the end of the file"));
                }
                return Ok(Some((pos + 8, read_exact_at(r, pos + 8, size as usize)?)));
            }
            pos += 8 + size + (size & 1);
        }
        return Ok(None);
    }
    if !head.starts_with(b"ID3") {
        return Ok(None);
    }
    let header = read_exact_at(r, 0, 10)?;
    let len = 10 + synchsafe(&header[6..10]);
    if len > MAX_BLOCK || len > file_len {
        return Err(unreadable("an ID3v2 tag runs past the end of the file"));
    }
    Ok(Some((0, read_exact_at(r, 0, len as usize)?)))
}

/// Adds one ID3 frame to the fingerprint if it is DJ Data.
fn frame(id: &str, major: u8, flags: u8, tag_unsync: bool, raw: &[u8], fp: &mut DjFingerprint) {
    let interesting = matches!(id, "GEOB" | "GEO" | "RVA2" | "TXXX" | "TXX");
    if !interesting {
        return;
    }
    let (opaque, body) = match major {
        3 => {
            // %ijk00000: compression, encryption, grouping identity.
            let opaque = flags & 0xc0 != 0;
            let skip = if flags & 0x20 != 0 { 1 } else { 0 };
            (opaque, raw.get(skip..).unwrap_or_default().to_vec())
        }
        4 => {
            // %0h00kmnp: grouping, compression, encryption, unsynchronisation,
            // data length indicator.
            let opaque = flags & 0x0c != 0;
            let mut skip = 0;
            if flags & 0x40 != 0 {
                skip += 1;
            }
            if flags & 0x01 != 0 {
                skip += 4;
            }
            let rest = raw.get(skip..).unwrap_or_default();
            let body = if flags & 0x02 != 0 || tag_unsync {
                deunsync(rest)
            } else {
                rest.to_vec()
            };
            (opaque, body)
        }
        _ => (false, raw.to_vec()),
    };
    if opaque {
        fp.items.push(DjItem {
            id: id.to_owned(),
            description: String::new(),
            mime: None,
            sha256: Sha256::digest(raw).into(),
        });
        return;
    }
    let (description, mime) = match id {
        "GEOB" | "GEO" => match geob_fields(&body) {
            Some((mime, description)) if is_dj_geob_description(&description) => {
                (description, Some(mime))
            }
            _ => return,
        },
        "RVA2" => {
            let end = body.iter().position(|&b| b == 0).unwrap_or(body.len());
            let ident = String::from_utf8_lossy(&body[..end]).into_owned();
            if !is_dj_rva2(&ident) {
                return;
            }
            (ident, None)
        }
        _ => match body.split_first() {
            Some((&encoding, rest)) => {
                let (description, _) = encoded_string(encoding, rest);
                if !is_dj_text_key(&description) {
                    return;
                }
                (description, None)
            }
            None => return,
        },
    };
    fp.items.push(DjItem {
        id: id.to_owned(),
        description,
        mime,
        sha256: Sha256::digest(&body).into(),
    });
}

/// A GEOB's MIME type and description.
fn geob_fields(body: &[u8]) -> Option<(String, String)> {
    let (&encoding, rest) = body.split_first()?;
    let mime_end = rest.iter().position(|&b| b == 0)?;
    let mime = String::from_utf8_lossy(&rest[..mime_end]).into_owned();
    let rest = &rest[mime_end + 1..];
    let (_filename, used) = encoded_string(encoding, rest);
    let (description, _) = encoded_string(encoding, rest.get(used..)?);
    Some((mime, description))
}

/// Decodes a terminated string in an ID3 text encoding; returns it and the bytes used
/// (terminator included).
fn encoded_string(encoding: u8, data: &[u8]) -> (String, usize) {
    match encoding {
        1 | 2 => {
            let mut end = 0;
            while end + 1 < data.len() && !(data[end] == 0 && data[end + 1] == 0) {
                end += 2;
            }
            let bytes = &data[..end.min(data.len())];
            let used = (end + 2).min(data.len());
            let mut big_endian = encoding == 2;
            let mut units = bytes.as_chunks::<2>().0.iter().peekable();
            if encoding == 1 {
                match units.peek() {
                    Some(&&[0xfe, 0xff]) => {
                        big_endian = true;
                        units.next();
                    }
                    Some(&&[0xff, 0xfe]) => {
                        units.next();
                    }
                    _ => {}
                }
            }
            let units: Vec<u16> = units
                .map(|u| {
                    if big_endian {
                        u16::from_be_bytes([u[0], u[1]])
                    } else {
                        u16::from_le_bytes([u[0], u[1]])
                    }
                })
                .collect();
            (String::from_utf16_lossy(&units), used)
        }
        _ => {
            let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
            let used = (end + 1).min(data.len());
            let s = if encoding == 3 {
                String::from_utf8_lossy(&data[..end]).into_owned()
            } else {
                data[..end].iter().map(|&b| char::from(b)).collect()
            };
            (s, used)
        }
    }
}

// ---------------------------------------------------------------------------------------
// WAV and AIFF

/// Walks the chunks of a RIFF/WAVE (little-endian) or FORM/AIFF (big-endian) file.
fn chunks<R: Read + Seek>(
    r: &mut R,
    file_len: u64,
    big_endian: bool,
    out: &mut Scan,
) -> Result<(), FingerprintError> {
    let mut pos = 12;
    while pos + 8 <= file_len {
        let h = read_exact_at(r, pos, 8)?;
        let size_bytes = [h[4], h[5], h[6], h[7]];
        let size = u64::from(if big_endian {
            u32::from_be_bytes(size_bytes)
        } else {
            u32::from_le_bytes(size_bytes)
        });
        let id: [u8; 4] = [h[0], h[1], h[2], h[3]];
        if id.eq_ignore_ascii_case(b"id3 ") {
            if size > MAX_BLOCK || pos + 8 + size > file_len {
                return Err(unreadable("the ID3 chunk runs past the end of the file"));
            }
            let tag = read_exact_at(r, pos + 8, size as usize)?;
            id3v2(&tag, &mut out.fingerprint)?;
            out.id3_chunk_id.get_or_insert(id);
        }
        pos += 8 + size + (size & 1);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// MP4

/// An MP4 box: its type and contents.
type Mp4Box<'a> = ([u8; 4], &'a [u8]);

/// The boxes directly inside `data`.
fn boxes(mut data: &[u8]) -> Result<Vec<Mp4Box<'_>>, FingerprintError> {
    let mut out = Vec::new();
    while data.len() >= 8 {
        let size = u64::from(u32::from_be_bytes([data[0], data[1], data[2], data[3]]));
        let kind = [data[4], data[5], data[6], data[7]];
        let (header, size) = match size {
            0 => (8, data.len() as u64),
            1 => {
                let large = data
                    .get(8..16)
                    .ok_or_else(|| unreadable("truncated MP4 box"))?;
                (16, u64::from_be_bytes(large.try_into().unwrap()))
            }
            n => (8, n),
        };
        if size < header || size > data.len() as u64 {
            return Err(unreadable("an MP4 box runs past its parent"));
        }
        out.push((kind, &data[header as usize..size as usize]));
        data = &data[size as usize..];
    }
    Ok(out)
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Result<Option<&'a [u8]>, FingerprintError> {
    Ok(boxes(data)?
        .into_iter()
        .find(|(k, _)| k == kind)
        .map(|(_, d)| d))
}

fn mp4<R: Read + Seek>(r: &mut R, file_len: u64, out: &mut Scan) -> Result<(), FingerprintError> {
    let mut pos = 0;
    let mut moov = None;
    while pos + 8 <= file_len {
        let h = read_exact_at(r, pos, 8)?;
        let mut size = u64::from(u32::from_be_bytes([h[0], h[1], h[2], h[3]]));
        let mut header = 8;
        if size == 1 {
            size = u64::from_be_bytes(read_exact_at(r, pos + 8, 8)?.try_into().unwrap());
            header = 16;
        } else if size == 0 {
            size = file_len - pos;
        }
        if size < header {
            return Err(unreadable("an MP4 box is smaller than its header"));
        }
        if &h[4..8] == b"moov" {
            if size > MAX_BLOCK || pos + size > file_len {
                return Err(unreadable("the moov box runs past the end of the file"));
            }
            moov = Some(read_exact_at(r, pos + header, (size - header) as usize)?);
            break;
        }
        pos += size;
    }
    let Some(moov) = moov else {
        return Err(unreadable("no moov box"));
    };
    let Some(udta) = child(&moov, b"udta")? else {
        return Ok(());
    };
    let Some(meta) = child(udta, b"meta")? else {
        return Ok(());
    };
    // ISO `meta` is a full box (version and flags first); QuickTime's isn't.
    let meta = if meta.get(4..8) == Some(b"hdlr") {
        meta
    } else {
        meta.get(4..).unwrap_or_default()
    };
    let Some(ilst) = child(meta, b"ilst")? else {
        return Ok(());
    };
    for (kind, item) in boxes(ilst)? {
        if &kind != b"----" {
            continue;
        }
        let mut mean = None;
        let mut name = None;
        let mut hasher = Sha256::new();
        for (k, d) in boxes(item)? {
            match &k {
                b"mean" => mean = Some(String::from_utf8_lossy(d.get(4..).unwrap_or_default())),
                b"name" => name = Some(String::from_utf8_lossy(d.get(4..).unwrap_or_default())),
                b"data" => {
                    hasher.update((d.len() as u64).to_be_bytes());
                    hasher.update(d);
                }
                _ => {}
            }
        }
        if mean.as_deref().is_some_and(is_dj_mp4_mean) {
            out.fingerprint.items.push(DjItem {
                id: "----".into(),
                description: name.unwrap_or_default().into_owned(),
                mime: None,
                sha256: hasher.finalize().into(),
            });
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// FLAC, Ogg

fn flac<R: Read + Seek>(r: &mut R, mut pos: u64, out: &mut Scan) -> Result<(), FingerprintError> {
    loop {
        let h = read_exact_at(r, pos, 4)?;
        let last = h[0] & 0x80 != 0;
        let kind = h[0] & 0x7f;
        let len = u64::from(u32::from_be_bytes([0, h[1], h[2], h[3]]));
        if kind == 4 {
            let block = read_exact_at(r, pos + 4, len as usize)?;
            vorbis_comments(&block, &mut out.fingerprint)?;
        }
        if kind == 127 {
            return Err(unreadable("invalid FLAC metadata block"));
        }
        pos += 4 + len;
        if last {
            return Ok(());
        }
    }
}

fn vorbis_comments(data: &[u8], fp: &mut DjFingerprint) -> Result<(), FingerprintError> {
    let bad = || unreadable("damaged Vorbis Comments");
    let u32_at = |at: usize| -> Result<usize, FingerprintError> {
        let b = data.get(at..at + 4).ok_or_else(bad)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let mut pos = 4 + u32_at(0)?;
    let count = u32_at(pos)?;
    pos += 4;
    for _ in 0..count {
        let len = u32_at(pos)?;
        pos += 4;
        let comment = data.get(pos..pos + len).ok_or_else(bad)?;
        pos += len;
        let eq = comment
            .iter()
            .position(|&b| b == b'=')
            .unwrap_or(comment.len());
        let key = String::from_utf8_lossy(&comment[..eq]);
        if is_dj_text_key(&key) {
            fp.items.push(DjItem {
                id: "VORBIS".into(),
                description: key.into_owned(),
                mime: None,
                sha256: Sha256::digest(comment.get(eq + 1..).unwrap_or_default()).into(),
            });
        }
    }
    Ok(())
}

/// Reassembles the comment header (the second packet of the first logical stream) of an
/// Ogg file.
fn ogg<R: Read + Seek>(r: &mut R, out: &mut Scan) -> Result<(), FingerprintError> {
    let mut pos = 0;
    let mut serial = None;
    let mut packets: Vec<Vec<u8>> = vec![Vec::new()];
    loop {
        let h = read_exact_at(r, pos, 27)?;
        if &h[..4] != b"OggS" {
            return Err(unreadable("lost Ogg page sync"));
        }
        let page_serial = u32::from_le_bytes([h[14], h[15], h[16], h[17]]);
        let segments = read_exact_at(r, pos + 27, usize::from(h[26]))?;
        let body_len: u64 = segments.iter().map(|&s| u64::from(s)).sum();
        let body_start = pos + 27 + u64::from(h[26]);
        if *serial.get_or_insert(page_serial) == page_serial {
            let body = read_exact_at(r, body_start, body_len as usize)?;
            let mut at = 0;
            for &lace in &segments {
                let packet = packets.last_mut().expect("never empty");
                packet.extend_from_slice(&body[at..at + usize::from(lace)]);
                at += usize::from(lace);
                if packet.len() as u64 > MAX_BLOCK {
                    return Err(unreadable("the Ogg comment header is too large"));
                }
                if lace < 255 {
                    if packets.len() == 2 {
                        let comment = packets.pop().expect("two packets");
                        return ogg_comment_packet(&comment, &mut out.fingerprint);
                    }
                    packets.push(Vec::new());
                }
            }
        }
        pos = body_start + body_len;
    }
}

fn ogg_comment_packet(packet: &[u8], fp: &mut DjFingerprint) -> Result<(), FingerprintError> {
    if let Some(rest) = packet.strip_prefix(b"\x03vorbis") {
        vorbis_comments(rest, fp)
    } else if let Some(rest) = packet.strip_prefix(b"OpusTags") {
        vorbis_comments(rest, fp)
    } else if packet.starts_with(b"\x7fFLAC") || packet.starts_with(b"\x80theora") {
        Err(unreadable("unsupported Ogg stream"))
    } else {
        // Speex: the comment packet is bare Vorbis Comments.
        vorbis_comments(packet, fp)
    }
}

// ---------------------------------------------------------------------------------------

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
) -> Result<Vec<u8>, FingerprintError> {
    r.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0; n];
    match r.read_exact(&mut buf) {
        Ok(()) => Ok(buf),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
            Err(unreadable("the file ends in the middle of a header"))
        }
        Err(e) => Err(e.into()),
    }
}
