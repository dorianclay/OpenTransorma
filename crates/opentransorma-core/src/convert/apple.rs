//! AAC and ALAC on macOS, through AudioToolbox's Extended Audio File Services
//! (`ExtAudioFile`), which runs Apple's own encoders and writes an `.m4a`.
//!
//! The samples are handed over as 32-bit signed integers at full scale (a 16-bit sample
//! `s` as `s << 16`); the file's format is AAC-LC at the chosen bit rate, or ALAC at the
//! source's bit depth, so ALAC drops only bits that are zero. AAC is encoded at the
//! source's sample rate up to 48 kHz; above that, `ExtAudioFile` resamples to 48 or
//! 44.1 kHz (what AAC-LC holds).

use std::ffi::c_void;
use std::fs::File;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::pcm::PcmReader;
use super::{ConvertError, Format, Progress};

type OSStatus = i32;
type ExtAudioFileRef = *mut c_void;
type AudioConverterRef = *mut c_void;
type CFURLRef = *const c_void;

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
#[allow(non_snake_case)]
struct AudioStreamBasicDescription {
    mSampleRate: f64,
    mFormatID: u32,
    mFormatFlags: u32,
    mBytesPerPacket: u32,
    mFramesPerPacket: u32,
    mBytesPerFrame: u32,
    mChannelsPerFrame: u32,
    mBitsPerChannel: u32,
    mReserved: u32,
}

#[repr(C)]
#[allow(non_snake_case)]
struct AudioBuffer {
    mNumberChannels: u32,
    mDataByteSize: u32,
    mData: *mut c_void,
}

#[repr(C)]
#[allow(non_snake_case)]
struct AudioBufferList {
    mNumberBuffers: u32,
    mBuffers: [AudioBuffer; 1],
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
#[allow(non_snake_case)]
struct AudioValueRange {
    mMinimum: f64,
    mMaximum: f64,
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn ExtAudioFileCreateWithURL(
        url: CFURLRef,
        file_type: u32,
        format: *const AudioStreamBasicDescription,
        channel_layout: *const c_void,
        flags: u32,
        out: *mut ExtAudioFileRef,
    ) -> OSStatus;
    fn ExtAudioFileSetProperty(
        file: ExtAudioFileRef,
        id: u32,
        size: u32,
        data: *const c_void,
    ) -> OSStatus;
    fn ExtAudioFileGetProperty(
        file: ExtAudioFileRef,
        id: u32,
        size: *mut u32,
        data: *mut c_void,
    ) -> OSStatus;
    fn ExtAudioFileWrite(
        file: ExtAudioFileRef,
        frames: u32,
        data: *const AudioBufferList,
    ) -> OSStatus;
    fn ExtAudioFileDispose(file: ExtAudioFileRef) -> OSStatus;
    fn AudioConverterSetProperty(
        converter: AudioConverterRef,
        id: u32,
        size: u32,
        data: *const c_void,
    ) -> OSStatus;
    fn AudioConverterGetPropertyInfo(
        converter: AudioConverterRef,
        id: u32,
        size: *mut u32,
        writable: *mut u8,
    ) -> OSStatus;
    fn AudioConverterGetProperty(
        converter: AudioConverterRef,
        id: u32,
        size: *mut u32,
        data: *mut c_void,
    ) -> OSStatus;
    fn AudioFormatGetProperty(
        id: u32,
        specifier_size: u32,
        specifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> OSStatus;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFURLCreateFromFileSystemRepresentation(
        allocator: *const c_void,
        buffer: *const u8,
        length: isize,
        is_directory: u8,
    ) -> CFURLRef;
    fn CFRelease(cf: *const c_void);
}

const fn fourcc(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

const FORMAT_LINEAR_PCM: u32 = fourcc(b"lpcm");
const FORMAT_AAC: u32 = fourcc(b"aac ");
const FORMAT_ALAC: u32 = fourcc(b"alac");
const FILE_M4A: u32 = fourcc(b"m4af");
const FILE_FLAGS_ERASE: u32 = 1;
const FLAG_SIGNED_INTEGER: u32 = 1 << 2;
const FLAG_PACKED: u32 = 1 << 3;
const PROPERTY_CLIENT_FORMAT: u32 = fourcc(b"cfmt");
const PROPERTY_AUDIO_CONVERTER: u32 = fourcc(b"acnv");
const PROPERTY_CONVERTER_CONFIG: u32 = fourcc(b"accf");
const CONVERTER_ENCODE_BIT_RATE: u32 = fourcc(b"brat");
const CONVERTER_APPLICABLE_BIT_RATES: u32 = fourcc(b"aebr");
const CONVERTER_CODEC_QUALITY: u32 = fourcc(b"cdqu");
const QUALITY_MAX: u32 = 0x7F;
const FORMAT_PROPERTY_FORMAT_INFO: u32 = fourcc(b"fmti");

/// Frames handed to the encoder per write.
const CHUNK_FRAMES: usize = 8192;

/// An OSStatus as text: a four-character code when it is one, else the number.
fn status_text(status: OSStatus) -> String {
    let bytes = status.to_be_bytes();
    if bytes.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        format!("'{}'", String::from_utf8_lossy(&bytes))
    } else {
        status.to_string()
    }
}

fn check(status: OSStatus, what: &str) -> Result<(), ConvertError> {
    if status == 0 {
        Ok(())
    } else {
        Err(ConvertError::Encode(format!(
            "{what} failed ({})",
            status_text(status)
        )))
    }
}

/// An open `ExtAudioFile`, disposed of on drop (which finishes the file).
struct ExtFile(ExtAudioFileRef);

impl ExtFile {
    fn create(path: &Path, format: &AudioStreamBasicDescription) -> Result<Self, ConvertError> {
        let bytes = path.as_os_str().as_bytes();
        let length = isize::try_from(bytes.len())
            .map_err(|_| ConvertError::Encode("the path is too long".into()))?;
        // SAFETY: `bytes` is valid for `length` bytes; the URL is released below.
        let url = unsafe {
            CFURLCreateFromFileSystemRepresentation(std::ptr::null(), bytes.as_ptr(), length, 0)
        };
        if url.is_null() {
            return Err(ConvertError::Encode(
                "the path can't be made a file URL".into(),
            ));
        }
        let mut file: ExtAudioFileRef = std::ptr::null_mut();
        // SAFETY: every pointer is valid for the call; `file` receives the new reference.
        let status = unsafe {
            ExtAudioFileCreateWithURL(
                url,
                FILE_M4A,
                format,
                std::ptr::null(),
                FILE_FLAGS_ERASE,
                &mut file,
            )
        };
        // SAFETY: `url` came from a Create function and is released once.
        unsafe { CFRelease(url) };
        check(status, "creating the file")?;
        Ok(Self(file))
    }

    fn set<T>(&self, id: u32, value: &T, what: &str) -> Result<(), ConvertError> {
        let size = u32::try_from(std::mem::size_of::<T>()).unwrap_or(u32::MAX);
        // SAFETY: `value` is a valid `T` of `size` bytes, as the property expects.
        let status =
            unsafe { ExtAudioFileSetProperty(self.0, id, size, std::ptr::from_ref(value).cast()) };
        check(status, what)
    }

    fn converter(&self) -> Result<AudioConverterRef, ConvertError> {
        let mut converter: AudioConverterRef = std::ptr::null_mut();
        let mut size = u32::try_from(std::mem::size_of::<AudioConverterRef>()).unwrap_or(8);
        // SAFETY: the property is an `AudioConverterRef`, owned by the file.
        let status = unsafe {
            ExtAudioFileGetProperty(
                self.0,
                PROPERTY_AUDIO_CONVERTER,
                &mut size,
                std::ptr::from_mut(&mut converter).cast(),
            )
        };
        check(status, "reaching the encoder")?;
        if converter.is_null() {
            return Err(ConvertError::Encode("the file has no encoder".into()));
        }
        Ok(converter)
    }

    /// Writes interleaved full-scale `i32` samples.
    fn write(&self, samples: &mut [i32], channels: usize) -> Result<(), ConvertError> {
        let frames = samples.len() / channels;
        let list = AudioBufferList {
            mNumberBuffers: 1,
            mBuffers: [AudioBuffer {
                mNumberChannels: u32::try_from(channels).unwrap_or(0),
                mDataByteSize: u32::try_from(std::mem::size_of_val(samples))
                    .map_err(|_| ConvertError::Encode("a chunk is too large".into()))?,
                mData: samples.as_mut_ptr().cast(),
            }],
        };
        // SAFETY: the buffer list describes `samples`, valid for the call.
        let status =
            unsafe { ExtAudioFileWrite(self.0, u32::try_from(frames).unwrap_or(0), &list) };
        check(status, "encoding")
    }

    /// Finishes the file.
    fn close(mut self) -> Result<(), ConvertError> {
        let file = std::mem::replace(&mut self.0, std::ptr::null_mut());
        // SAFETY: `file` is a live reference, disposed of once.
        check(unsafe { ExtAudioFileDispose(file) }, "finishing the file")
    }
}

impl Drop for ExtFile {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: a live reference, disposed of once.
            unsafe { ExtAudioFileDispose(self.0) };
        }
    }
}

/// Sets the AAC encoder's bit rate: `kbps`, else the nearest rate it offers below it
/// (mono, or a low sample rate, tops out lower), else the lowest it offers. Returns the
/// rate set, in kbps.
fn set_bit_rate(file: &ExtFile, kbps: u32) -> Result<u32, ConvertError> {
    let converter = file.converter()?;
    let quality = QUALITY_MAX;
    // SAFETY: the property is a `u32`. Best effort: the default quality is fine too.
    unsafe {
        AudioConverterSetProperty(
            converter,
            CONVERTER_CODEC_QUALITY,
            4,
            std::ptr::from_ref(&quality).cast(),
        )
    };
    let mut size = 0u32;
    // SAFETY: asks how large the list of applicable rates is.
    let status = unsafe {
        AudioConverterGetPropertyInfo(
            converter,
            CONVERTER_APPLICABLE_BIT_RATES,
            &mut size,
            std::ptr::null_mut(),
        )
    };
    let mut rates: Vec<AudioValueRange> = Vec::new();
    if status == 0 && size > 0 {
        rates.resize(
            size as usize / std::mem::size_of::<AudioValueRange>(),
            AudioValueRange::default(),
        );
        // SAFETY: `rates` holds `size` bytes of `AudioValueRange`s.
        let status = unsafe {
            AudioConverterGetProperty(
                converter,
                CONVERTER_APPLICABLE_BIT_RATES,
                &mut size,
                rates.as_mut_ptr().cast(),
            )
        };
        if status != 0 {
            rates.clear();
        }
        rates.truncate(size as usize / std::mem::size_of::<AudioValueRange>());
    }
    let wanted = f64::from(kbps * 1000);
    let offered: Vec<f64> = rates
        .iter()
        .map(|r| r.mMaximum)
        .filter(|r| *r > 0.0)
        .collect();
    let bit_rate = if offered.is_empty() || offered.contains(&wanted) {
        wanted
    } else {
        offered
            .iter()
            .copied()
            .filter(|r| *r <= wanted)
            .fold(None, |best: Option<f64>, r| {
                Some(best.map_or(r, |b| b.max(r)))
            })
            .or_else(|| offered.iter().copied().reduce(f64::min))
            .unwrap_or(wanted)
    };
    let value = bit_rate as u32;
    // SAFETY: the property is a `u32`.
    let status = unsafe {
        AudioConverterSetProperty(
            converter,
            CONVERTER_ENCODE_BIT_RATE,
            4,
            std::ptr::from_ref(&value).cast(),
        )
    };
    check(status, "setting the bit rate")?;
    // Tell the file the encoder's settings changed (a null property list).
    let config: *const c_void = std::ptr::null();
    file.set(
        PROPERTY_CONVERTER_CONFIG,
        &config,
        "applying the encoder settings",
    )?;
    Ok(value / 1000)
}

/// Fills in the rest of a compressed format's description from its format ID, rate,
/// channels and flags.
fn complete(format: &mut AudioStreamBasicDescription) -> Result<(), ConvertError> {
    let mut size = u32::try_from(std::mem::size_of::<AudioStreamBasicDescription>()).unwrap_or(40);
    // SAFETY: the property fills in an `AudioStreamBasicDescription` in place.
    let status = unsafe {
        AudioFormatGetProperty(
            FORMAT_PROPERTY_FORMAT_INFO,
            0,
            std::ptr::null(),
            &mut size,
            std::ptr::from_mut(format).cast(),
        )
    };
    check(status, "describing the format")
}

/// Encodes everything `reader` holds into an `.m4a` at `dest` (a new file), as AAC at
/// `kbps` or as ALAC. Returns notes for the user.
pub(crate) fn encode(
    reader: &mut PcmReader,
    dest: &Path,
    format: Format,
    kbps: u32,
    progress: &mut Progress<'_>,
) -> Result<Vec<String>, ConvertError> {
    let channels = reader.channels;
    let channel_count = u32::try_from(channels).unwrap_or(0);
    let mut notes = Vec::new();
    let mut file_format = AudioStreamBasicDescription {
        mChannelsPerFrame: channel_count,
        ..AudioStreamBasicDescription::default()
    };
    match format {
        Format::Alac => {
            let (flag, bits) = match reader.bits {
                ..=16 => (1, 16),
                17..=20 => (2, 20),
                21..=24 => (3, 24),
                _ => (4, 32),
            };
            file_format.mFormatID = FORMAT_ALAC;
            file_format.mFormatFlags = flag;
            file_format.mSampleRate = f64::from(reader.rate);
            file_format.mFramesPerPacket = 4096;
            if bits != reader.bits {
                notes.push(format!(
                    "Its {}-bit audio is stored as {bits}-bit ALAC.",
                    reader.bits
                ));
            }
        }
        Format::Aac => {
            let rate = match reader.rate {
                r if r <= 48_000 => r,
                r if r % 11_025 == 0 => 44_100,
                _ => 48_000,
            };
            if rate != reader.rate {
                notes.push(format!(
                    "Resampled from {} kHz to {} kHz, the most AAC holds.",
                    f64::from(reader.rate) / 1000.0,
                    f64::from(rate) / 1000.0
                ));
            }
            file_format.mFormatID = FORMAT_AAC;
            file_format.mSampleRate = f64::from(rate);
        }
        Format::Flac => return Err(ConvertError::NotAvailable("FLAC through AudioToolbox")),
    }
    complete(&mut file_format)?;

    let file = ExtFile::create(dest, &file_format)?;
    let client = AudioStreamBasicDescription {
        mSampleRate: f64::from(reader.rate),
        mFormatID: FORMAT_LINEAR_PCM,
        mFormatFlags: FLAG_SIGNED_INTEGER | FLAG_PACKED,
        mBytesPerPacket: 4 * channel_count,
        mFramesPerPacket: 1,
        mBytesPerFrame: 4 * channel_count,
        mChannelsPerFrame: channel_count,
        mBitsPerChannel: 32,
        mReserved: 0,
    };
    file.set(PROPERTY_CLIENT_FORMAT, &client, "setting the input format")?;
    if format == Format::Aac {
        let set = set_bit_rate(&file, kbps)?;
        if set != kbps {
            notes.push(format!(
                "Encoded at {set} kbps, the nearest rate the encoder offers for this audio."
            ));
        }
    }

    let shift = 32 - reader.bits;
    let mut pending: Vec<i32> = Vec::new();
    let mut done = 0u64;
    loop {
        progress.check()?;
        let read = reader.read(&mut pending)?;
        if read == 0 && pending.is_empty() {
            break;
        }
        if read > 0 && pending.len() < CHUNK_FRAMES * channels {
            continue;
        }
        let frames = pending.len() / channels;
        if shift > 0 {
            for s in &mut pending {
                *s <<= shift;
            }
        }
        file.write(&mut pending, channels)?;
        pending.clear();
        done += frames as u64;
        progress.report(done)?;
    }
    file.close()?;
    // Make sure it reached the disk before the Tags are written and it is placed.
    File::options().write(true).open(dest)?.sync_all()?;
    Ok(notes)
}
