//! Applying a [`TagEdit`] to a file with lofty's format-specific types. lofty's generic
//! `Tag` loses format-specific items, so it is never used to write.
//!
//! Where an edited field already exists in the file, its new values go into the same
//! kind of item (the same ID3 frame or `TXXX` description, MP4 atom or Vorbis key
//! spelling). A field the file doesn't have yet goes into the item the reader maps to
//! that name, if lofty knows one that reads back as the same name; otherwise into a
//! custom item (`TXXX`, `----:com.apple.iTunes:`, a Vorbis key of that name).

use std::borrow::Cow;
use std::fs::File;
use std::io::Seek;
use std::str::FromStr;

use lofty::TextEncoding;
use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, FileType};
use lofty::flac::FlacFile;
use lofty::id3::v2::{
    CommentFrame, ExtendedTextFrame, Frame, FrameId, Id3v2Tag, Id3v2Version, TextInformationFrame,
    TimestampFrame,
};
use lofty::iff::aiff::AiffFile;
use lofty::iff::wav::WavFile;
use lofty::mp4::{Atom, AtomData, AtomIdent, Ilst, Mp4File};
use lofty::mpeg::MpegFile;
use lofty::ogg::tag::VorbisComments;
use lofty::ogg::{OggPictureStorage, OpusFile, SpeexFile, VorbisFile};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::tag::items::{Lang, Timestamp};
use lofty::tag::{Tag, TagType};

use super::keep_v24::{self, Placeholders, RawFrame};
use super::{CoverEdit, FieldEdit, TagEdit, WriteError};
use crate::tags::dj_data::is_dj_mp4_mean;
use crate::tags::native::{normalise, vorbis_name};

/// An I/O error in lofty's error chain (e.g. a refused download) is about the file, not
/// its format.
fn io_in_chain(e: &(dyn std::error::Error + 'static)) -> Option<std::io::Error> {
    let mut source = Some(e);
    while let Some(err) = source {
        if let Some(io) = err.downcast_ref::<std::io::Error>() {
            return Some(std::io::Error::new(io.kind(), io.to_string()));
        }
        source = err.source();
    }
    None
}

fn lofty_error(e: lofty::error::FileEncodingError) -> WriteError {
    match io_in_chain(&e) {
        Some(io) => WriteError::from_io(io),
        None => WriteError::WriteFailed(e.to_string()),
    }
}

fn read_error(e: lofty::error::FileParseError) -> WriteError {
    match io_in_chain(&e) {
        Some(io) => WriteError::from_io(io),
        None => WriteError::Unreadable(e.to_string()),
    }
}

fn invalid(why: impl Into<String>) -> WriteError {
    WriteError::InvalidEdit(why.into())
}

/// Writes `edit` into `file` (a temporary copy), which holds a `file_type` file.
/// `id3_chunk_id` is the case of a WAV file's existing ID3 chunk, which is kept.
pub(super) fn apply(
    file: &mut File,
    file_type: FileType,
    edit: &TagEdit,
    id3_chunk_id: Option<[u8; 4]>,
) -> Result<(), WriteError> {
    // Pictures must be read, or they'd be dropped from the rewritten tag.
    let parse = ParseOptions::new()
        .read_cover_art(true)
        .max_junk_bytes(crate::tags::MAX_JUNK_BYTES);
    let base = WriteOptions::new().parse_options(parse);
    let cover = edit.cover.as_ref().map(cover_picture).transpose()?;
    match file_type {
        FileType::Mpeg => {
            let original = keep_v24::original_frames(file)?;
            let f = MpegFile::read_from(file, parse).map_err(read_error)?;
            let seed = f
                .ape()
                .map(|t| Tag::from(t.clone()))
                .or_else(|| f.id3v1().map(|t| Tag::from(t.clone())));
            let tag = id3v2_or_seed(f.id3v2(), seed);
            write_id3v2(file, tag, original, edit, cover, base)
        }
        FileType::Wav => {
            let original = keep_v24::original_frames(file)?;
            let f = WavFile::read_from(file, parse).map_err(read_error)?;
            let seed = f.riff_info().map(|t| Tag::from(t.clone()));
            let tag = id3v2_or_seed(f.id3v2(), seed);
            let lowercase = id3_chunk_id == Some(*b"id3 ");
            write_id3v2(
                file,
                tag,
                original,
                edit,
                cover,
                base.uppercase_id3v2_chunk(!lowercase),
            )
        }
        FileType::Aiff => {
            let original = keep_v24::original_frames(file)?;
            let f = AiffFile::read_from(file, parse).map_err(read_error)?;
            let seed = f.text_chunks().map(|t| Tag::from(t.clone()));
            let tag = id3v2_or_seed(f.id3v2(), seed);
            write_id3v2(file, tag, original, edit, cover, base)
        }
        FileType::Mp4 => {
            let f = Mp4File::read_from(file, parse).map_err(read_error)?;
            let mut ilst = f.ilst().cloned().unwrap_or_default();
            for change in &edit.fields {
                mp4_field(&mut ilst, change)?;
            }
            mp4_numbers(&mut ilst, edit)?;
            if let Some(cover) = cover {
                mp4_cover(&mut ilst, cover);
            }
            save(file, &ilst, base)
        }
        FileType::Flac => {
            let f = FlacFile::read_from(file, parse).map_err(read_error)?;
            let mut tag = match (f.vorbis_comments(), f.id3v2()) {
                (Some(t), _) => t.clone(),
                // The reader shows a FLAC's ID3v2 tag when it has no Vorbis Comments;
                // carry its fields over so they don't disappear.
                (None, Some(id3)) => VorbisComments::from(Tag::from(id3.clone())),
                (None, None) => VorbisComments::default(),
            };
            // A FLAC's pictures are blocks of their own; writing the Vorbis Comments
            // rewrites them from the tag's list, so move them into it.
            for (picture, info) in f.pictures() {
                tag.insert_picture(picture.clone(), Some(*info))
                    .map_err(|e| WriteError::Unreadable(e.to_string()))?;
            }
            write_vorbis(file, tag, edit, cover, base)
        }
        FileType::Vorbis => {
            let f = VorbisFile::read_from(file, parse).map_err(read_error)?;
            write_vorbis(file, f.vorbis_comments().clone(), edit, cover, base)
        }
        FileType::Opus => {
            let f = OpusFile::read_from(file, parse).map_err(read_error)?;
            write_vorbis(file, f.vorbis_comments().clone(), edit, cover, base)
        }
        FileType::Speex => {
            let f = SpeexFile::read_from(file, parse).map_err(read_error)?;
            write_vorbis(file, f.vorbis_comments().clone(), edit, cover, base)
        }
        other => Err(WriteError::Unsupported(format!("{other:?}"))),
    }
}

fn save<T: TagExt>(file: &mut File, tag: &T, options: WriteOptions) -> Result<(), WriteError> {
    file.rewind().map_err(WriteError::from_io)?;
    tag.save_to(file, options).map_err(lofty_error)
}

/// The front cover to write, or `None` to remove it.
fn cover_picture(cover: &CoverEdit) -> Result<Option<Picture>, WriteError> {
    match cover {
        CoverEdit::Remove => Ok(None),
        CoverEdit::Replace(bytes) => {
            let mut picture = picture(bytes)?;
            picture.set_pic_type(PictureType::CoverFront);
            Ok(Some(picture))
        }
    }
}

/// `bytes` as a picture, if they are a JPEG, PNG, GIF, BMP or TIFF image.
pub(super) fn picture(bytes: &[u8]) -> Result<Picture, WriteError> {
    let picture = Picture::from_reader(&mut &bytes[..])
        .map_err(|e| invalid(format!("the cover isn't a picture: {e}")))?;
    match picture.mime_type() {
        Some(MimeType::Jpeg | MimeType::Png | MimeType::Gif | MimeType::Bmp | MimeType::Tiff) => {
            Ok(picture)
        }
        _ => Err(invalid(
            "the cover isn't a JPEG, PNG, GIF, BMP or TIFF image",
        )),
    }
}

// ---------------------------------------------------------------------------------------
// ID3v2 (MP3, WAV, AIFF)

/// The file's ID3v2 tag, or a new one holding the fields the reader showed from the
/// file's other tag (ID3v1, APE, RIFF INFO, AIFF text chunks), which an ID3v2 tag hides.
fn id3v2_or_seed(tag: Option<&Id3v2Tag>, seed: Option<Tag>) -> (Id3v2Tag, bool) {
    match tag {
        Some(t) => (t.clone(), true),
        None => (seed.map(seed_id3v2).unwrap_or_default(), false),
    }
}

fn seed_id3v2(mut seed: Tag) -> Id3v2Tag {
    // lofty has no ID3v2 frame for a bare year; it is the recording date (`TDRC`).
    let years: Vec<String> = seed
        .take(ItemKey::Year)
        .filter_map(|item| item.value().text().map(str::to_owned))
        .collect();
    if seed.get_string(ItemKey::RecordingDate).is_none()
        && let Some(year) = years.into_iter().next()
    {
        seed.insert_text(ItemKey::RecordingDate, year);
    }
    Id3v2Tag::from(seed)
}

/// `original` holds the ID3v2.4-only frames of the file's ID3v2.3 tag, as stored.
fn write_id3v2(
    file: &mut File,
    (mut tag, existed): (Id3v2Tag, bool),
    original: Vec<RawFrame>,
    edit: &TagEdit,
    cover: Option<Option<Picture>>,
    mut options: WriteOptions,
) -> Result<(), WriteError> {
    // Keep the version that was read. lofty can't write ID3v2.2; such a tag and a new
    // one become ID3v2.3.
    let read_version = existed.then(|| tag.original_version());
    if read_version == Some(Id3v2Version::V4) {
        edit_id3v2(&mut tag, edit, cover)?;
        return save(file, &tag, options.use_id3v23(false));
    }
    // lofty drops ID3v2.4-only frames from a v2.3 tag; hide them from it (keep_v24.rs).
    let original = if read_version == Some(Id3v2Version::V3) {
        original
    } else {
        Vec::new()
    };
    let mut placeholders = Placeholders::untouched(&mut tag, original, edit);
    edit_id3v2(&mut tag, edit, cover)?;
    placeholders.edited(&mut tag);
    save(file, &tag, options.use_id3v23(true))?;
    placeholders.restore(file)
}

fn edit_id3v2(
    tag: &mut Id3v2Tag,
    edit: &TagEdit,
    cover: Option<Option<Picture>>,
) -> Result<(), WriteError> {
    for change in &edit.fields {
        id3_field(tag, change)?;
    }
    id3_numbers(tag, edit)?;
    if let Some(cover) = cover {
        tag.remove_picture_type(PictureType::CoverFront);
        if let Some(picture) = cover {
            tag.insert_picture(picture);
        }
    }
    Ok(())
}

/// The field name the reader gives an ID3v2 frame (mirrors `native.rs`), or `None` for
/// frames it doesn't show.
pub(super) fn id3_frame_field(frame: &Frame<'_>) -> Option<String> {
    let id = frame.id_str();
    Some(match frame {
        Frame::Text(_) if id == "TCON" => "GENRE".into(),
        Frame::Text(_) | Frame::Timestamp(_) | Frame::Url(_) | Frame::KeyValue(_) => {
            normalise(TagType::Id3v2, id)
        }
        Frame::UserText(f) => normalise(TagType::Id3v2, &f.description),
        Frame::Comment(f) if f.description.is_empty() => "COMMENT".into(),
        Frame::Comment(f) => f.description.to_uppercase(),
        Frame::UnsynchronizedText(_) => "LYRICS".into(),
        Frame::UserUrl(f) if f.description.is_empty() => "WXXX".into(),
        Frame::UserUrl(f) => f.description.to_uppercase(),
        _ => return None,
    })
}

/// Where a field's values go in an ID3v2 tag.
enum Id3Slot {
    Text(String),
    Timestamp(String),
    UserText(String),
    Comment { lang: Lang, description: String },
}

const TIMESTAMP_FRAMES: &[&str] = &["TDRC", "TDOR", "TDRL", "TDEN", "TDTG"];

fn is_frame_id(id: &str) -> bool {
    id.len() == 4
        && id
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// The slot for a field the tag doesn't have yet.
fn new_id3_slot(field: &str) -> Id3Slot {
    if field == "COMMENT" {
        return Id3Slot::Comment {
            lang: *b"XXX",
            description: String::new(),
        };
    }
    if field == "GENRE" {
        return Id3Slot::Text("TCON".into());
    }
    // The reader names a `TBPM` frame `TBPM` (lofty has no Vorbis name for it), so the
    // tag editor writes an ID3 BPM under that name, into the frame every ID3 reader knows.
    if field == "TBPM" {
        return Id3Slot::Text("TBPM".into());
    }
    let mapped = ItemKey::from_key(TagType::VorbisComments, field)
        .and_then(|k| k.map_key(TagType::Id3v2))
        // Only a key that the reader maps back to the same name.
        .filter(|id| normalise(TagType::Id3v2, id) == field);
    match mapped {
        Some(id) if is_frame_id(id) && id.starts_with('T') && id != "TXXX" => {
            if TIMESTAMP_FRAMES.contains(&id) {
                Id3Slot::Timestamp(id.into())
            } else {
                Id3Slot::Text(id.into())
            }
        }
        // A `TXXX` description lofty knows (e.g. `MusicBrainz Album Id`).
        Some(description) if !is_frame_id(description) => Id3Slot::UserText(description.into()),
        _ => Id3Slot::UserText(field.into()),
    }
}

fn id3_field(tag: &mut Id3v2Tag, change: &FieldEdit) -> Result<(), WriteError> {
    let field = change.field.as_str();
    if super::is_number_pair(field) {
        return Ok(());
    }
    let mut slot = None;
    for frame in tag.iter() {
        if id3_frame_field(frame).as_deref() == Some(field) {
            slot = Some(match frame {
                Frame::Text(_) => Id3Slot::Text(frame.id_str().to_owned()),
                Frame::Timestamp(_) => Id3Slot::Timestamp(frame.id_str().to_owned()),
                Frame::UserText(f) => Id3Slot::UserText(f.description.to_string()),
                Frame::Comment(f) => Id3Slot::Comment {
                    lang: f.language,
                    description: f.description.to_string(),
                },
                // URLs, involved-people lists: not written as text.
                _ => return Err(WriteError::ProtectedField(field.to_owned())),
            });
            break;
        }
    }
    tag.retain(|frame| id3_frame_field(frame).as_deref() != Some(field));
    let values = change.new_values();
    if values.is_empty() {
        return Ok(());
    }
    let joined = values.join("\0");
    let frame = match slot.unwrap_or_else(|| new_id3_slot(field)) {
        Id3Slot::Text(id) => Frame::Text(TextInformationFrame::new(
            frame_id(id)?,
            TextEncoding::UTF8,
            joined,
        )),
        Id3Slot::UserText(description) => Frame::UserText(ExtendedTextFrame::new(
            TextEncoding::UTF8,
            description,
            joined,
        )),
        Id3Slot::Timestamp(id) => {
            let [value] = values[..] else {
                return Err(invalid(format!("{field} holds one date")));
            };
            let timestamp = Timestamp::from_str(value.trim())
                .map_err(|_| invalid(format!("{value:?} isn't a date (YYYY-MM-DD)")))?;
            Frame::Timestamp(TimestampFrame::new(
                frame_id(id)?,
                TextEncoding::UTF8,
                timestamp,
            ))
        }
        Id3Slot::Comment { lang, description } => {
            let [value] = values[..] else {
                return Err(invalid(format!("{field} holds one value")));
            };
            Frame::Comment(CommentFrame::new(
                TextEncoding::UTF8,
                lang,
                description,
                value.to_owned(),
            ))
        }
    };
    tag.insert(frame);
    Ok(())
}

fn frame_id(id: String) -> Result<FrameId<'static>, WriteError> {
    FrameId::new(Cow::Owned(id)).map_err(|e| invalid(e.to_string()))
}

/// `TRCK` and `TPOS` hold "number/total".
fn id3_numbers(tag: &mut Id3v2Tag, edit: &TagEdit) -> Result<(), WriteError> {
    for (id, number, total) in [
        ("TRCK", "TRACKNUMBER", "TRACKTOTAL"),
        ("TPOS", "DISCNUMBER", "DISCTOTAL"),
    ] {
        let edit_number = find(edit, number);
        let edit_total = find(edit, total);
        if edit_number.is_none() && edit_total.is_none() {
            continue;
        }
        let frame_id = FrameId::Valid(Cow::Borrowed(id));
        let current = tag.get_text(&frame_id).unwrap_or_default().to_owned();
        let (cur_number, cur_total) = match current.split_once('/') {
            Some((n, t)) => (n.trim().to_owned(), t.trim().to_owned()),
            None => (current.trim().to_owned(), String::new()),
        };
        let new_number = match edit_number {
            Some(f) => single(f)?.unwrap_or_default(),
            None => cur_number,
        };
        let new_total = match edit_total {
            Some(f) => single(f)?.unwrap_or_default(),
            // "7/12" typed as the number replaces the total too.
            None if new_number.contains('/') => String::new(),
            None => cur_total,
        };
        let value = match (new_number.is_empty(), new_total.is_empty()) {
            (true, true) => None,
            (false, true) => Some(new_number),
            (false, false) => Some(format!("{new_number}/{new_total}")),
            (true, false) => {
                return Err(invalid(format!(
                    "{total} needs {number} in this file's ID3 tag"
                )));
            }
        };
        let _ = tag.remove(&frame_id);
        if let Some(value) = value {
            tag.insert(Frame::Text(TextInformationFrame::new(
                frame_id,
                TextEncoding::UTF8,
                value,
            )));
        }
    }
    Ok(())
}

fn find<'a>(edit: &'a TagEdit, field: &str) -> Option<&'a FieldEdit> {
    edit.fields.iter().find(|f| f.field == field)
}

/// The one value of a field that holds one (`None` removes it).
fn single(change: &FieldEdit) -> Result<Option<String>, WriteError> {
    match change.new_values()[..] {
        [] => Ok(None),
        [v] => Ok(Some(v.trim().to_owned())),
        _ => Err(invalid(format!("{} holds one value", change.field))),
    }
}

// ---------------------------------------------------------------------------------------
// MP4

/// The field name the reader gives an MP4 atom (mirrors `native.rs`).
fn mp4_atom_field(ident: &AtomIdent<'_>) -> Option<String> {
    match ident {
        AtomIdent::Fourcc(fourcc) if fourcc == b"trkn" || fourcc == b"disk" => None,
        AtomIdent::Fourcc(fourcc) => {
            let key: String = fourcc.iter().map(|b| char::from(*b)).collect();
            Some(normalise(TagType::Mp4Ilst, &key))
        }
        AtomIdent::Freeform { mean, .. } if is_dj_mp4_mean(mean) => None,
        AtomIdent::Freeform { mean, name } => Some(
            match ItemKey::from_key(TagType::Mp4Ilst, &format!("----:{mean}:{name}")) {
                Some(key) => vorbis_name(key, name),
                None => name.to_uppercase(),
            },
        ),
    }
}

fn new_mp4_ident(field: &str) -> AtomIdent<'static> {
    let mapped =
        ItemKey::from_key(TagType::VorbisComments, field).and_then(|k| k.map_key(TagType::Mp4Ilst));
    if let Some(key) = mapped {
        let ident = if let Some(rest) = key.strip_prefix("----:") {
            rest.split_once(':')
                .map(|(mean, name)| AtomIdent::Freeform {
                    mean: Cow::Owned(mean.to_owned()),
                    name: Cow::Owned(name.to_owned()),
                })
        } else {
            let bytes: Option<Vec<u8>> = key.chars().map(|c| u8::try_from(c).ok()).collect();
            bytes
                .and_then(|b| <[u8; 4]>::try_from(b).ok())
                .map(AtomIdent::Fourcc)
        };
        if let Some(ident) = ident
            && mp4_atom_field(&ident).as_deref() == Some(field)
        {
            return ident;
        }
    }
    AtomIdent::Freeform {
        mean: Cow::Borrowed("com.apple.iTunes"),
        name: Cow::Owned(field.to_owned()),
    }
}

fn mp4_field(ilst: &mut Ilst, change: &FieldEdit) -> Result<(), WriteError> {
    let field = change.field.as_str();
    if super::is_number_pair(field) {
        return Ok(());
    }
    let existing = (&*ilst)
        .into_iter()
        .find(|atom| mp4_atom_field(atom.ident()).as_deref() == Some(field))
        .map(|atom| {
            let kind = atom.data().next().cloned();
            (atom.ident().clone().into_owned(), kind)
        });
    ilst.retain(|atom| mp4_atom_field(atom.ident()).as_deref() != Some(field));
    let values = change.new_values();
    if values.is_empty() {
        return Ok(());
    }
    let (ident, kind) = existing.unwrap_or_else(|| (new_mp4_ident(field), None));
    let is_cpil = matches!(&ident, AtomIdent::Fourcc(f) if f == b"cpil");
    let data = values
        .iter()
        .map(|v| match &kind {
            _ if is_cpil => match v.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" => Ok(AtomData::Bool(true)),
                "0" | "false" | "no" => Ok(AtomData::Bool(false)),
                _ => Err(invalid(format!("{field} is 1 or 0"))),
            },
            Some(AtomData::Bool(_)) => Ok(AtomData::Bool(matches!(v.trim(), "1" | "true"))),
            Some(AtomData::SignedInteger(_) | AtomData::UnsignedInteger(_)) => v
                .trim()
                .parse()
                .map(AtomData::SignedInteger)
                .map_err(|_| invalid(format!("{field} is a whole number"))),
            _ => Ok(AtomData::UTF8((*v).to_owned())),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(atom) = Atom::from_collection(ident, data) {
        ilst.insert(atom);
    }
    Ok(())
}

fn mp4_numbers(ilst: &mut Ilst, edit: &TagEdit) -> Result<(), WriteError> {
    let number = |f: &FieldEdit| -> Result<Option<(u32, Option<u32>)>, WriteError> {
        let Some(v) = single(f)? else {
            return Ok(None);
        };
        let bad = || invalid(format!("{} is a number: {v:?}", f.field));
        let (n, t) = match v.split_once('/') {
            Some((n, t)) => (n, Some(t.trim().parse().map_err(|_| bad())?)),
            None => (v.as_str(), None),
        };
        Ok(Some((n.trim().parse().map_err(|_| bad())?, t)))
    };
    if let Some(f) = find(edit, "TRACKNUMBER") {
        match number(f)? {
            Some((n, t)) => {
                ilst.set_track(n);
                if let (Some(t), None) = (t, find(edit, "TRACKTOTAL")) {
                    ilst.set_track_total(t);
                }
            }
            None => ilst.remove_track(),
        }
    }
    if let Some(f) = find(edit, "TRACKTOTAL") {
        match number(f)? {
            Some((t, _)) => ilst.set_track_total(t),
            None => ilst.remove_track_total(),
        }
    }
    if let Some(f) = find(edit, "DISCNUMBER") {
        match number(f)? {
            Some((n, t)) => {
                ilst.set_disk(n);
                if let (Some(t), None) = (t, find(edit, "DISCTOTAL")) {
                    ilst.set_disk_total(t);
                }
            }
            None => ilst.remove_disk(),
        }
    }
    if let Some(f) = find(edit, "DISCTOTAL") {
        match number(f)? {
            Some((t, _)) => ilst.set_disk_total(t),
            None => ilst.remove_disk_total(),
        }
    }
    Ok(())
}

/// MP4 pictures carry no type; the first `covr` image is the front cover.
fn mp4_cover(ilst: &mut Ilst, cover: Option<Picture>) {
    let rest: Vec<Picture> = ilst
        .pictures()
        .into_iter()
        .flatten()
        .skip(1)
        .cloned()
        .collect();
    ilst.remove_pictures();
    for picture in cover.into_iter().chain(rest) {
        ilst.insert_picture(picture);
    }
}

// ---------------------------------------------------------------------------------------
// Vorbis Comments (FLAC, Ogg Vorbis, Opus, Speex)

fn write_vorbis(
    file: &mut File,
    mut tag: VorbisComments,
    edit: &TagEdit,
    cover: Option<Option<Picture>>,
    options: WriteOptions,
) -> Result<(), WriteError> {
    for change in &edit.fields {
        vorbis_field(&mut tag, change);
    }
    if let Some(cover) = cover {
        tag.remove_picture_type(PictureType::CoverFront);
        if let Some(picture) = cover {
            tag.insert_picture(picture, None)
                .map_err(|e| invalid(format!("the cover can't be used: {e}")))?;
        }
    }
    save(file, &tag, options)
}

/// Replaces a field's comments in place: the new values take the position and key
/// spelling of the field's first existing comment; other comments keep their order.
fn vorbis_field(tag: &mut VorbisComments, change: &FieldEdit) {
    let field = change.field.as_str();
    let values = change.new_values();
    let items: Vec<(String, String)> = tag.take_items().collect();
    let mut placed = false;
    let mut out = Vec::with_capacity(items.len() + values.len());
    for (key, value) in items {
        if normalise(TagType::VorbisComments, &key) != field {
            out.push((key, value));
        } else if !placed {
            placed = true;
            out.extend(values.iter().map(|v| (key.clone(), (*v).to_owned())));
        }
    }
    if !placed {
        let key = ItemKey::from_key(TagType::VorbisComments, field)
            .and_then(|k| k.map_key(TagType::VorbisComments))
            .filter(|k| normalise(TagType::VorbisComments, k) == field)
            .unwrap_or(field);
        out.extend(values.iter().map(|v| (key.to_owned(), (*v).to_owned())));
    }
    for (key, value) in out {
        tag.push(key, value);
    }
}
