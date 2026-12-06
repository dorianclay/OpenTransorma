//! AAC on Windows, through Media Foundation: a sink writer to an MPEG-4 file, which puts
//! Windows' own AAC encoder (an MFT) between the 16-bit PCM handed to it and the file.
//!
//! The encoder takes 16-bit PCM at 44.1 or 48 kHz, mono or stereo, and encodes AAC-LC
//! at 96, 128, 160 or 192 kbps only; the caller converts to that first.
//!
//! This module depends on nothing else in the crate, so it can be type-checked alone.

use std::path::Path;

use windows::Win32::Media::MediaFoundation::{
    IMFSinkWriter, MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_TRANSCODE_CONTAINERTYPE, MF_VERSION, MFAudioFormat_AAC,
    MFAudioFormat_PCM, MFCreateAttributes, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFCreateSinkWriterFromURL, MFMediaType_Audio, MFSTARTUP_NOSOCKET, MFShutdown, MFStartup,
    MFTranscodeContainerType_MPEG4,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::core::HSTRING;

/// `RPC_E_CHANGED_MODE`: COM was already set up on this thread, single-threaded.
const RPC_E_CHANGED_MODE: i32 = 0x8001_0106_u32 as i32;

fn failed(what: &str) -> impl Fn(windows::core::Error) -> String + '_ {
    move |e| format!("{what} failed: {}", e.message())
}

/// COM and Media Foundation, started for the life of a writer on this thread.
struct Session {
    com: bool,
}

impl Session {
    fn start() -> Result<Self, String> {
        // SAFETY: plain calls; each successful start is matched in `drop`.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let com = hr.is_ok();
        if !com && hr.0 != RPC_E_CHANGED_MODE {
            return Err(format!("starting COM failed: {}", hr.message()));
        }
        // SAFETY: as above.
        if let Err(e) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) } {
            if com {
                // SAFETY: matches the successful CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
            return Err(format!(
                "Media Foundation isn't available on this Windows (an N edition needs the Media Feature Pack): {}",
                e.message()
            ));
        }
        Ok(Self { com })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: matches the successful starts in `start`.
        unsafe {
            let _ = MFShutdown();
            if self.com {
                CoUninitialize();
            }
        }
    }
}

/// An `.m4a` being written with AAC.
pub(crate) struct AacWriter {
    // Dropped before the session.
    writer: IMFSinkWriter,
    stream: u32,
    rate: u32,
    channels: u32,
    frames: u64,
    _session: Session,
}

impl AacWriter {
    /// Creates `path` (an MPEG-4 file whatever its extension) for `channels` (1 or 2)
    /// of 16-bit PCM at `rate` (44.1 or 48 kHz), encoded at `kbps` (96, 128, 160 or
    /// 192).
    pub fn create(path: &Path, rate: u32, channels: u32, kbps: u32) -> Result<Self, String> {
        let session = Session::start()?;
        let block = channels * 2;
        // SAFETY: Media Foundation is started; every interface comes from MF itself and
        // the GUIDs are its own constants.
        unsafe {
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 1).map_err(failed("creating the attributes"))?;
            let attributes = attributes.ok_or("creating the attributes failed")?;
            attributes
                .SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)
                .map_err(failed("choosing MPEG-4"))?;
            let writer =
                MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attributes)
                    .map_err(failed("creating the file"))?;

            let output = MFCreateMediaType().map_err(failed("describing AAC"))?;
            output
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                .map_err(failed("describing AAC"))?;
            output
                .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)
                .map_err(failed("describing AAC"))?;
            output
                .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
                .map_err(failed("describing AAC"))?;
            output
                .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)
                .map_err(failed("describing AAC"))?;
            output
                .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)
                .map_err(failed("describing AAC"))?;
            output
                .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, kbps * 1000 / 8)
                .map_err(failed("setting the bit rate"))?;
            let stream = writer
                .AddStream(&output)
                .map_err(failed("adding the AAC stream"))?;

            let input = MFCreateMediaType().map_err(failed("describing the input"))?;
            input
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                .map_err(failed("describing the input"))?;
            input
                .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)
                .map_err(failed("describing the input"))?;
            input
                .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
                .map_err(failed("describing the input"))?;
            input
                .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)
                .map_err(failed("describing the input"))?;
            input
                .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)
                .map_err(failed("describing the input"))?;
            input
                .SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, block)
                .map_err(failed("describing the input"))?;
            input
                .SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate * block)
                .map_err(failed("describing the input"))?;
            writer
                .SetInputMediaType(stream, &input, None)
                .map_err(failed("setting up the AAC encoder"))?;
            writer.BeginWriting().map_err(failed("starting to write"))?;
            Ok(Self {
                writer,
                stream,
                rate,
                channels,
                frames: 0,
                _session: session,
            })
        }
    }

    /// Encodes interleaved 16-bit samples.
    pub fn write(&mut self, samples: &[i16]) -> Result<(), String> {
        if samples.is_empty() {
            return Ok(());
        }
        let bytes = std::mem::size_of_val(samples);
        let len = u32::try_from(bytes).map_err(|_| "a chunk is too large".to_owned())?;
        let frames = (samples.len() / self.channels as usize) as u64;
        let time = |frames: u64| {
            i64::try_from(frames * 10_000_000 / u64::from(self.rate)).unwrap_or(i64::MAX)
        };
        // SAFETY: the buffer is locked while `bytes` bytes are copied into it, and holds
        // at least that many.
        unsafe {
            let buffer = MFCreateMemoryBuffer(len).map_err(failed("allocating a buffer"))?;
            let mut data: *mut u8 = std::ptr::null_mut();
            buffer
                .Lock(&mut data, None, None)
                .map_err(failed("locking a buffer"))?;
            std::ptr::copy_nonoverlapping(samples.as_ptr().cast::<u8>(), data, bytes);
            buffer.Unlock().map_err(failed("unlocking a buffer"))?;
            buffer
                .SetCurrentLength(len)
                .map_err(failed("filling a buffer"))?;
            let sample = MFCreateSample().map_err(failed("creating a sample"))?;
            sample
                .AddBuffer(&buffer)
                .map_err(failed("filling a sample"))?;
            let start = time(self.frames);
            sample
                .SetSampleTime(start)
                .map_err(failed("timing a sample"))?;
            sample
                .SetSampleDuration(time(self.frames + frames) - start)
                .map_err(failed("timing a sample"))?;
            self.writer
                .WriteSample(self.stream, &sample)
                .map_err(failed("encoding"))?;
        }
        self.frames += frames;
        Ok(())
    }

    /// Finishes the file.
    pub fn finish(self) -> Result<(), String> {
        // SAFETY: the writer is live and finalized once.
        unsafe { self.writer.Finalize() }.map_err(failed("finishing the file"))
    }
}
