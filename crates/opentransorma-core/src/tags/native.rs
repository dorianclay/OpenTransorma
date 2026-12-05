//! Format-specific Tag reading. lofty's generic `Tag` drops fields it has no key for
//! (custom `TXXX` frames, freeform MP4 atoms), so text Tags are read from each format's
//! own tag instead.

use std::io::{Read, Seek};

use lofty::aac::AacFile;
use lofty::ape::{ApeFile, ApeTag};
use lofty::config::ParseOptions;
use lofty::file::{AudioFile, FileType};
use lofty::flac::FlacFile;
use lofty::id3::v2::{Frame, Id3v2Tag, Id3v2Version};
use lofty::iff::aiff::AiffFile;
use lofty::iff::wav::{WavFile, WavFormat};
use lofty::mp4::{AtomData, AtomIdent, Ilst, Mp4Codec, Mp4File};
use lofty::mpeg::{Layer, MpegFile};
use lofty::musepack::MpcFile;
use lofty::ogg::tag::VorbisComments;
use lofty::ogg::{OpusFile, SpeexFile, VorbisFile};
use lofty::prelude::*;
use lofty::properties::FileProperties;
use lofty::tag::{ItemValue, Tag, TagType};
use lofty::wavpack::WavPackFile;

use super::dj_data::{is_dj_mp4_mean, is_dj_text_key};
use super::{AudioProperties, FileTags, TagValue, UnimportableCause, codec_name};

type Error = Box<dyn std::error::Error + Send + Sync>;

/// A file the reader refuses for a reason of its own rather than lofty's.
#[derive(Debug, thiserror::Error)]
#[error("{1}")]
pub(super) struct Refused(pub UnimportableCause, pub &'static str);

fn refuse(cause: UnimportableCause, why: &'static str) -> Error {
    Box::new(Refused(cause, why))
}

pub(super) fn read<R: Read + Seek>(
    reader: &mut R,
    file_type: FileType,
    options: ParseOptions,
) -> Result<FileTags, Error> {
    let mut out = Collector::default();
    let (properties, codec) = match file_type {
        FileType::Mpeg => {
            let f = MpegFile::read_from(reader, options)?;
            out.mpeg(&f);
            let codec = match f.properties().layer() {
                Layer::Layer1 => "MP1",
                Layer::Layer2 => "MP2",
                Layer::Layer3 => "MP3",
            };
            (props(f.properties()), codec)
        }
        FileType::Mp4 => {
            let f = Mp4File::read_from(reader, options)?;
            if f.properties().is_drm_protected() {
                return Err(refuse(
                    UnimportableCause::Protected,
                    "the file is DRM-protected",
                ));
            }
            if let Some(t) = f.ilst() {
                out.ilst(t);
            }
            let codec = match f.properties().codec() {
                Some(Mp4Codec::AAC) => "AAC",
                Some(Mp4Codec::ALAC) => "ALAC",
                Some(Mp4Codec::MP3) => "MP3",
                Some(Mp4Codec::FLAC) => "FLAC",
                _ => {
                    return Err(refuse(
                        UnimportableCause::Unsupported,
                        "unsupported MP4 audio codec",
                    ));
                }
            };
            (props(f.properties()), codec)
        }
        FileType::Flac => {
            let f = FlacFile::read_from(reader, options)?;
            if let Some(t) = f.vorbis_comments() {
                out.vorbis(t);
            } else if let Some(t) = f.id3v2() {
                out.id3v2(t);
            }
            (props(f.properties()), codec_name(&file_type))
        }
        FileType::Vorbis => {
            let f = VorbisFile::read_from(reader, options)?;
            out.vorbis(f.vorbis_comments());
            (props(f.properties()), codec_name(&file_type))
        }
        FileType::Opus => {
            let f = OpusFile::read_from(reader, options)?;
            out.vorbis(f.vorbis_comments());
            (props(f.properties()), codec_name(&file_type))
        }
        FileType::Speex => {
            let f = SpeexFile::read_from(reader, options)?;
            out.vorbis(f.vorbis_comments());
            (props(f.properties()), codec_name(&file_type))
        }
        FileType::Wav => {
            let f = WavFile::read_from(reader, options)?;
            if let Some(t) = f.id3v2() {
                out.id3v2(t);
            } else if let Some(t) = f.riff_info() {
                out.generic(&t.clone().into(), TagType::RiffInfo);
            }
            let codec = match f.properties().format() {
                WavFormat::PCM => "PCM",
                WavFormat::IEEE_FLOAT => "PCM float",
                _ => "unknown",
            };
            (props(f.properties()), codec)
        }
        FileType::Aiff => {
            let f = AiffFile::read_from(reader, options)?;
            if let Some(t) = f.id3v2() {
                out.id3v2(t);
            } else if let Some(t) = f.text_chunks() {
                out.generic(&t.clone().into(), TagType::AiffText);
            }
            (props(f.properties()), codec_name(&file_type))
        }
        FileType::Aac => {
            let f = AacFile::read_from(reader, options)?;
            if let Some(t) = f.id3v2() {
                out.id3v2(t);
            } else if let Some(t) = f.id3v1() {
                out.generic(&t.clone().into(), TagType::Id3v1);
                out.id3_version = Some("ID3v1");
            }
            (props(f.properties()), codec_name(&file_type))
        }
        FileType::Ape => {
            let f = ApeFile::read_from(reader, options)?;
            if let Some(t) = f.ape() {
                out.ape(t);
            }
            (props(f.properties()), codec_name(&file_type))
        }
        FileType::WavPack => {
            let f = WavPackFile::read_from(reader, options)?;
            if let Some(t) = f.ape() {
                out.ape(t);
            }
            (props(f.properties()), codec_name(&file_type))
        }
        FileType::Mpc => {
            let f = MpcFile::read_from(reader, options)?;
            if let Some(t) = f.ape() {
                out.ape(t);
            }
            (props(f.properties()), codec_name(&file_type))
        }
        _ => {
            return Err(refuse(
                UnimportableCause::Unsupported,
                "unsupported file type",
            ));
        }
    };
    Ok(out.finish(&properties, codec))
}

/// The text Tags of an MPEG file lofty read, with `properties` found elsewhere (the
/// lenient reader's, from the player).
pub(super) fn mpeg_tags(f: &MpegFile, mut properties: AudioProperties) -> FileTags {
    let mut out = Collector::default();
    out.mpeg(f);
    properties.id3_version = out.id3_version.map(str::to_owned);
    FileTags {
        values: out.values,
        properties,
        read_leniently: None,
    }
}

/// Gathers text Tag values, dropping DJ Data and anything binary.
#[derive(Default)]
struct Collector {
    values: Vec<TagValue>,
    id3_version: Option<&'static str>,
}

impl Collector {
    fn push(&mut self, field: String, value: &str) {
        if is_dj_text_key(&field) || !is_text(value) || value.trim().is_empty() {
            return;
        }
        self.values.push(TagValue {
            field,
            value: value.to_owned(),
        });
    }

    /// Pushes each value of a field that may hold several, `\0`-separated (ID3v2.4, APE).
    fn push_multi(&mut self, field: &str, value: &str) {
        for v in value.split('\0') {
            self.push(field.to_owned(), v);
        }
    }

    /// An MPEG file's ID3v2 tag, else its APE tag, else its ID3v1 tag.
    fn mpeg(&mut self, f: &MpegFile) {
        if let Some(t) = f.id3v2() {
            self.id3v2(t);
        } else if let Some(t) = f.ape() {
            self.ape(t);
        } else if let Some(t) = f.id3v1() {
            self.generic(&t.clone().into(), TagType::Id3v1);
            self.id3_version = Some("ID3v1");
        }
    }

    fn id3v2(&mut self, tag: &Id3v2Tag) {
        self.id3_version = Some(match tag.original_version() {
            Id3v2Version::V2 => "ID3v2.2",
            Id3v2Version::V3 => "ID3v2.3",
            Id3v2Version::V4 => "ID3v2.4",
        });
        for frame in tag {
            let id = frame.id_str();
            match frame {
                // Numeric genres such as `(17)` are resolved to names.
                Frame::Text(_) if id == "TCON" => {
                    for genre in tag.genres().into_iter().flatten() {
                        self.push("GENRE".into(), genre);
                    }
                }
                Frame::Text(f) => self.push_multi(&normalise(TagType::Id3v2, id), &f.value),
                Frame::UserText(f) => {
                    let field = normalise(TagType::Id3v2, &f.description);
                    self.push_multi(&field, &f.content);
                }
                Frame::Timestamp(f) => {
                    self.push(normalise(TagType::Id3v2, id), &f.timestamp.to_string());
                }
                Frame::Comment(f) => {
                    let field = if f.description.is_empty() {
                        "COMMENT".to_owned()
                    } else {
                        f.description.to_uppercase()
                    };
                    self.push(field, &f.content);
                }
                Frame::UnsynchronizedText(f) => self.push("LYRICS".into(), &f.content),
                Frame::Url(f) => self.push(normalise(TagType::Id3v2, id), f.url()),
                Frame::UserUrl(f) => {
                    let field = if f.description.is_empty() {
                        "WXXX".to_owned()
                    } else {
                        f.description.to_uppercase()
                    };
                    self.push(field, &f.content);
                }
                Frame::KeyValue(f) => {
                    let field = normalise(TagType::Id3v2, id);
                    for (role, name) in f.key_value_pairs.iter() {
                        self.push(field.clone(), &format!("{role}: {name}"));
                    }
                }
                // Pictures, GEOB, PRIV, POPM, UFID, chapters and other binary frames.
                _ => {}
            }
        }
    }

    fn ilst(&mut self, tag: &Ilst) {
        for atom in tag {
            let field = match atom.ident() {
                AtomIdent::Fourcc(fourcc) if fourcc == b"trkn" || fourcc == b"disk" => {
                    continue;
                }
                AtomIdent::Fourcc(fourcc) => {
                    let key: String = fourcc.iter().map(|b| char::from(*b)).collect();
                    normalise(TagType::Mp4Ilst, &key)
                }
                AtomIdent::Freeform { mean, name } => {
                    if is_dj_mp4_mean(mean) {
                        continue;
                    }
                    match ItemKey::from_key(TagType::Mp4Ilst, &format!("----:{mean}:{name}")) {
                        Some(key) => vorbis_name(key, name),
                        None => name.to_uppercase(),
                    }
                }
            };
            for data in atom.data() {
                match data {
                    AtomData::UTF8(s) | AtomData::UTF16(s) => self.push(field.clone(), s),
                    AtomData::SignedInteger(n) => self.push(field.clone(), &n.to_string()),
                    AtomData::UnsignedInteger(n) => self.push(field.clone(), &n.to_string()),
                    AtomData::Bool(b) => self.push(field.clone(), if *b { "1" } else { "0" }),
                    // Pictures and binary data, including DJ Data.
                    _ => {}
                }
            }
        }
        for (field, n) in [
            ("TRACKNUMBER", tag.track()),
            ("TRACKTOTAL", tag.track_total()),
            ("DISCNUMBER", tag.disk()),
            ("DISCTOTAL", tag.disk_total()),
        ] {
            if let Some(n) = n.filter(|n| *n > 0) {
                self.push(field.into(), &n.to_string());
            }
        }
    }

    fn vorbis(&mut self, tag: &VorbisComments) {
        for (key, value) in tag.items() {
            let upper = key.to_uppercase();
            // Pictures are base64 in a comment.
            if matches!(
                upper.as_str(),
                "METADATA_BLOCK_PICTURE" | "COVERART" | "COVERARTMIME"
            ) {
                continue;
            }
            self.push(normalise(TagType::VorbisComments, key), value);
        }
    }

    fn ape(&mut self, tag: &ApeTag) {
        for item in tag {
            let field = normalise(TagType::Ape, item.key());
            match item.value() {
                ItemValue::Text(s) | ItemValue::Locator(s) => self.push_multi(&field, s),
                ItemValue::Binary(_) => {}
            }
        }
    }

    /// Formats whose every field has a lofty key (ID3v1, RIFF INFO, AIFF text chunks).
    fn generic(&mut self, tag: &Tag, tag_type: TagType) {
        for item in tag.items() {
            if let Some(text) = item.value().text() {
                let native = item.key().map_key(tag_type).unwrap_or_default();
                let field = vorbis_name(item.key(), native);
                self.push(field, text);
            }
        }
    }

    fn finish(self, properties: &FileProperties, codec: &str) -> FileTags {
        FileTags {
            values: self.values,
            properties: AudioProperties {
                codec: Some(codec.to_owned()),
                sample_rate: properties.sample_rate(),
                bit_depth: properties.bit_depth(),
                channels: properties.channels(),
                duration_ms: Some(properties.duration().as_millis())
                    .filter(|ms| *ms > 0)
                    .and_then(|ms| u64::try_from(ms).ok()),
                id3_version: self.id3_version.map(str::to_owned),
            },
            read_leniently: None,
        }
    }
}

/// A format-specific key's normalised field name: the Vorbis Comment name of the same
/// field when lofty knows it, else the key itself in upper case.
pub(super) fn normalise(tag_type: TagType, key: &str) -> String {
    // These hold "number/total"; lofty maps them to the total as well as the number.
    match key.to_ascii_uppercase().as_str() {
        "TRCK" | "TRACK" => return "TRACKNUMBER".into(),
        "TPOS" | "DISC" => return "DISCNUMBER".into(),
        _ => {}
    }
    match ItemKey::from_key(tag_type, key) {
        Some(item) => vorbis_name(item, key),
        None => key.to_uppercase(),
    }
}

pub(super) fn vorbis_name(item: ItemKey, fallback: &str) -> String {
    item.map_key(TagType::VorbisComments)
        .map(str::to_owned)
        .unwrap_or_else(|| fallback.to_uppercase())
}

/// Binary payloads that slipped into a text field (control characters other than
/// line breaks and tabs) are never cached.
fn is_text(value: &str) -> bool {
    !value
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

fn props<P: Clone + Into<FileProperties>>(properties: &P) -> FileProperties {
    properties.clone().into()
}
