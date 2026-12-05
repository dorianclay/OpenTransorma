//! The audio key: a hash of a file's audio that tag edits don't change
//! (docs/spec/scanning.md, "Matching files to Songs"; research on the
//! `research/audio-hashing` branch).
//!
//! Each format's **audio payload** is located by parsing its container and skipping
//! every tag region (see `payload.rs`): MP3 frames between ID3v2 and the trailing
//! APE/Lyrics3/ID3v1 tags (without the Xing/Info frame), the audio track's samples in
//! an m4a (through its sample tables, so moved `mdat` offsets don't matter), FLAC
//! frames after the metadata blocks, Ogg page *bodies* of the audio pages (page headers
//! carry sequence numbers and CRCs that a retag renumbers), the WAV `data` chunk and
//! the AIFF `SSND` samples.
//!
//! The key is XXH3-128 over a scheme tag, the format, the payload length and four
//! 64 KiB slices centred at 1/8, 3/8, 5/8 and 7/8 of the payload. A payload of at most
//! four slices is hashed whole. So computing a key reads a few headers and at most
//! 256 KiB of audio (Ogg reads every page header, which is the whole file).
//!
//! Computing a key reads the file. On a thread that forbids downloads (see
//! [`crate::scan::forbid_downloads_on_this_thread`]), a cloud-only file fails with an
//! I/O error for which [`crate::scan::is_download_refused`] is true.

mod payload;
#[cfg(test)]
pub(crate) mod tests;

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use xxhash_rust::xxh3::Xxh3Default;

pub(crate) use payload::Payload;

/// The version of the audio-key scheme, stored beside each key
/// (`song.audio_key_version`). Keys of different versions are never compared; a change
/// to how payloads are located or sampled must bump it.
pub const AUDIO_KEY_VERSION: u32 = 1;

/// Bytes hashed from each of the four slices.
const SLICE: u64 = 64 * 1024;
const SLICES: u64 = 4;

/// XXH3-128 of a file's audio payload (see the module docs). Equal keys mean the same
/// audio; Tags, cover art and DJ Data don't take part.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct AudioKey([u8; 16]);

impl AudioKey {
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    /// `None` unless `bytes` is 16 bytes long, as stored in `song.audio_key`.
    pub fn from_slice(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(Self)
    }

    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl std::fmt::Debug for AudioKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AudioKey(")?;
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        write!(f, ")")
    }
}

/// Why a file has no audio key.
#[derive(Debug, thiserror::Error)]
pub enum AudioKeyError {
    /// Couldn't read the file (gone, no permission, or cloud-only on a thread that
    /// forbids downloads).
    #[error(transparent)]
    Io(#[from] io::Error),
    /// Not a format the audio key knows, or its container is damaged.
    #[error("can't find the audio in this file: {0}")]
    Unrecognised(String),
}

/// Computes the audio key of the local file at `path`.
pub fn audio_key(path: &Path) -> Result<AudioKey, AudioKeyError> {
    let mut reader = BufReader::with_capacity(64 * 1024, File::open(path)?);
    let payload = Payload::locate(&mut reader)?;
    hash(&mut reader, &payload)
}

/// Hashes the slices of a located payload.
fn hash<R: Read + Seek>(r: &mut R, payload: &Payload) -> Result<AudioKey, AudioKeyError> {
    let len = payload.len();
    if len == 0 {
        return Err(AudioKeyError::Unrecognised(
            "the file holds no audio".into(),
        ));
    }
    let mut hasher = Xxh3Default::new();
    hasher.update(b"OTv1");
    hasher.update(payload.format);
    hasher.update(&len.to_le_bytes());
    for (start, n) in slices(len) {
        payload.read_into(r, start, n, &mut |bytes| hasher.update(bytes))?;
    }
    Ok(AudioKey(hasher.digest128().to_be_bytes()))
}

/// The ranges of the payload to hash: the whole payload if it is no longer than four
/// slices, otherwise four slices centred at 1/8, 3/8, 5/8 and 7/8 of it.
fn slices(len: u64) -> Vec<(u64, u64)> {
    if len <= SLICE * SLICES {
        return vec![(0, len)];
    }
    (0..SLICES)
        .map(|i| {
            // len > 256 KiB, so len / 8 > 32 KiB and every slice fits.
            let centre = (u128::from(len) * u128::from(2 * i + 1) / 8) as u64;
            (centre - SLICE / 2, SLICE)
        })
        .collect()
}

/// Reads `n` bytes at `offset` into `buf` (cleared first).
fn read_at<R: Read + Seek>(r: &mut R, offset: u64, n: usize, buf: &mut Vec<u8>) -> io::Result<()> {
    r.seek(SeekFrom::Start(offset))?;
    buf.clear();
    buf.resize(n, 0);
    r.read_exact(buf)
}
