//! Keeping ID3v2.4-only frames in an ID3v2.3 tag (#81).
//!
//! lofty 0.25.5 drops every frame on a fixed list of ID3v2.4-only IDs when it writes
//! ID3v2.3 ([`V24_ONLY`], its `create_items_v3`), with no option to keep them. iTunes
//! and Mp3tag put sort frames (`TSOP`, `TSOA`, `TSOT`) in v2.3 tags, and Serato writes
//! `RVA2 SeratoGain` into them, so lofty alone would make such files uneditable.
//!
//! The workaround keeps lofty as the writer and hides these frames from its filter:
//!
//! 1. Before the edit, each such frame the edit doesn't touch is swapped, in place, for
//!    a raw frame under a placeholder ID (`TZ00`, `TZ01`…) holding the frame's original
//!    bytes, read by the core's own parser. lofty writes a raw frame as it is.
//! 2. After the edit, such a frame the edit wrote (`ARTISTSORT` → `TSOP`), or one
//!    lofty upgraded from ID3v2.2 or took from another tag, becomes a text frame under a
//!    placeholder ID, which lofty encodes for v2.3.
//! 3. After lofty saved, each placeholder's ID and flag bytes are overwritten with the
//!    real ones. Same length, so nothing else in the file moves: the tag size, padding
//!    and WAV/AIFF chunk sizes stay right. lofty never unsynchronises a v2.3 tag, so
//!    the frame headers sit where the parser finds them.
//!
//! An untouched frame is therefore byte-identical, flags included. Frames this can't
//! keep (an `RVA2` lofty merged with an identical one) are still dropped, and the write
//! guard refuses the save.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};

use lofty::id3::v2::{BinaryFrame, Frame, FrameId, Id3v2Tag, TextInformationFrame};

use super::apply::id3_frame_field;
use super::{TagEdit, WriteError};
use crate::tags::fingerprint::{first_id3v2, walk_id3v2};

/// The frames lofty 0.25.5 drops from an ID3v2.3 tag (`FRAMES_TO_DISCARD` in
/// `id3/v2/write/frame.rs`).
pub(super) const V24_ONLY: &[&str] = &[
    "ASPI", "EQU2", "RVA2", "SEEK", "SIGN", "TDEN", "TDRL", "TDTG", "TMOO", "TPRO", "TSOA", "TSOP",
    "TSOT", "TSST",
];

/// A frame of the original ID3v2.3 tag lofty would drop, as stored.
pub(super) struct RawFrame {
    id: String,
    flags: [u8; 2],
    data: Vec<u8>,
}

/// The ID3v2.4-only frames of a file's ID3v2.3 tag, in order. Empty for another
/// version or no tag. `file` is left at its start.
pub(super) fn original_frames(file: &mut File) -> Result<Vec<RawFrame>, WriteError> {
    let mut out = Vec::new();
    if let Some((_, tag)) = first_id3v2(file)?
        && tag[3] == 3
    {
        walk_id3v2(&tag, |f| {
            if V24_ONLY.contains(&f.id) {
                out.push(RawFrame {
                    id: f.id.to_owned(),
                    flags: f.flags,
                    data: f.data.to_vec(),
                });
            }
        })?;
    }
    file.rewind().map_err(WriteError::from_io)?;
    Ok(out)
}

/// The placeholders put into a tag, and the real frame IDs and flags they stand for.
#[derive(Default)]
pub(super) struct Placeholders {
    real: BTreeMap<String, ([u8; 4], [u8; 2])>,
    taken: BTreeSet<String>,
    next: usize,
}

impl Placeholders {
    /// Step 1: swaps the frames of `tag` (read from an ID3v2.3 tag) that `original`
    /// holds and `edit` doesn't touch for raw placeholder frames.
    pub fn untouched(tag: &mut Id3v2Tag, original: Vec<RawFrame>, edit: &TagEdit) -> Self {
        let mut this = Self {
            taken: tag.iter().map(|f| f.id_str().to_owned()).collect(),
            ..Self::default()
        };
        // Pair lofty's frames with the stored ones by ID, in order. lofty merges fully
        // identical frames as it reads, so an ID whose counts differ isn't paired.
        let mut stored: BTreeMap<String, Vec<RawFrame>> = BTreeMap::new();
        for frame in original {
            stored.entry(frame.id.clone()).or_default().push(frame);
        }
        let read: BTreeMap<&str, usize> = tag.iter().fold(BTreeMap::new(), |mut n, f| {
            *n.entry(f.id_str()).or_default() += 1;
            n
        });
        stored.retain(|id, frames| read.get(id.as_str()) == Some(&frames.len()));
        for frames in stored.values_mut() {
            frames.reverse(); // Popped in order.
        }
        let edited: BTreeSet<&str> = edit.fields.iter().map(|f| f.field.as_str()).collect();
        tag.retain_mut(|frame| {
            let Some(raw) = stored.get_mut(frame.id_str()).and_then(Vec::pop) else {
                return true;
            };
            let touched = id3_frame_field(frame).is_some_and(|f| edited.contains(f.as_str()));
            if !touched && let Some(id) = this.placeholder(&raw.id, raw.flags) {
                *frame = Frame::Binary(BinaryFrame::new(id, raw.data));
            }
            true
        });
        this
    }

    /// Step 2: swaps the ID3v2.4-only text frames still in `tag` (written by the edit,
    /// upgraded from ID3v2.2 or taken from another tag) for placeholder text frames.
    pub fn edited(&mut self, tag: &mut Id3v2Tag) {
        tag.retain_mut(|frame| {
            if !V24_ONLY.contains(&frame.id_str()) {
                return true;
            }
            let (encoding, value) = match frame {
                Frame::Text(f) => (f.encoding, f.value.to_string()),
                Frame::Timestamp(f) => (f.encoding, f.timestamp.to_string()),
                // Not a field (RVA2…): lofty drops it, and the guard sees it go.
                _ => return true,
            };
            let real = frame.id_str().to_owned();
            if let Some(id) = self.placeholder(&real, [0, 0]) {
                *frame = Frame::Text(TextInformationFrame::new(id, encoding, value));
            }
            true
        });
    }

    /// A new placeholder ID standing for `real` with `flags`, or `None` if they are
    /// used up (the frame is then dropped by lofty and the guard refuses the save).
    fn placeholder(&mut self, real: &str, flags: [u8; 2]) -> Option<FrameId<'static>> {
        const DIGITS: &[u8; 36] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        let real: [u8; 4] = real.as_bytes().try_into().ok()?;
        while self.next < DIGITS.len() * DIGITS.len() {
            let n = self.next;
            self.next += 1;
            let id = format!(
                "TZ{}{}",
                char::from(DIGITS[n / DIGITS.len()]),
                char::from(DIGITS[n % DIGITS.len()])
            );
            if self.taken.insert(id.clone()) {
                self.real.insert(id.clone(), (real, flags));
                return FrameId::new(Cow::Owned(id)).ok();
            }
        }
        None
    }

    /// Step 3: puts the real IDs and flags back in the ID3v2.3 tag lofty wrote to
    /// `file`.
    pub fn restore(&self, file: &mut File) -> Result<(), WriteError> {
        if self.real.is_empty() {
            return Ok(());
        }
        let failed = |why: &str| WriteError::WriteFailed(format!("keeping ID3v2.4 frames: {why}"));
        let (start, tag) = first_id3v2(file)?.ok_or_else(|| failed("the tag is gone"))?;
        if tag[3] != 3 || tag[5] & 0x80 != 0 {
            return Err(failed("the tag isn't a plain ID3v2.3 tag"));
        }
        let mut patches = Vec::new();
        walk_id3v2(&tag, |f| {
            if let Some((id, flags)) = self.real.get(f.id) {
                patches.push((start + f.header_at as u64, *id, *flags));
            }
        })?;
        if patches.len() != self.real.len() {
            return Err(failed("lofty didn't write every frame"));
        }
        for (at, id, flags) in patches {
            file.seek(SeekFrom::Start(at))
                .map_err(WriteError::from_io)?;
            file.write_all(&id).map_err(WriteError::from_io)?;
            file.seek(SeekFrom::Start(at + 8))
                .map_err(WriteError::from_io)?;
            file.write_all(&flags).map_err(WriteError::from_io)?;
        }
        Ok(())
    }
}
