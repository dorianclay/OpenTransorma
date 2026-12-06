//! FLAC, encoded in pure Rust with `flacenc` (Apache-2.0), frame by frame so a long
//! file never sits whole in memory.
//!
//! The stream header (`fLaC` and STREAMINFO, 42 bytes) is written last, over a
//! placeholder: only then are the frame sizes, the length and the MD5 of the audio
//! known. Frames are encoded a batch at a time on a few threads and written in order.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};

use flacenc::bitsink::ByteSink;
use flacenc::component::{BitRepr, Frame, Stream, StreamInfo};
use flacenc::config;
use flacenc::error::{Verified, Verify};
use flacenc::source::{Context, Fill, FrameBuf};

use super::pcm::PcmReader;
use super::{ConvertError, Progress};

/// The bits per sample FLAC holds (flacenc's range).
pub(crate) const MIN_BITS: u32 = 8;
pub(crate) const MAX_BITS: u32 = 24;

/// `fLaC`, the STREAMINFO block's header and STREAMINFO itself.
const HEADER_LEN: usize = 4 + 4 + 34;

fn encode_error(e: impl std::fmt::Debug) -> ConvertError {
    ConvertError::Encode(format!("{e:?}"))
}

/// Encodes everything `reader` holds into `out` (a new, empty file), as FLAC with the
/// source's sample rate, channels and bit depth.
pub(crate) fn encode(
    reader: &mut PcmReader,
    out: File,
    progress: &mut Progress<'_>,
) -> Result<(), ConvertError> {
    if !(MIN_BITS..=MAX_BITS).contains(&reader.bits) {
        return Err(ConvertError::Unsuitable(format!(
            "FLAC holds {MIN_BITS}- to {MAX_BITS}-bit audio, and this file has {}-bit samples",
            reader.bits
        )));
    }
    let channels = reader.channels;
    let bits = reader.bits as usize;
    let mut info = StreamInfo::new(reader.rate as usize, channels, bits).map_err(encode_error)?;
    let config = config::Encoder::default()
        .into_verified()
        .map_err(|(_, e)| encode_error(e))?;
    let block = config.block_size;
    let threads = std::thread::available_parallelism()
        .map_or(2, |n| n.get())
        .clamp(1, 8);
    let batch = threads * 4;

    let mut out = BufWriter::new(out);
    out.write_all(&[0; HEADER_LEN])?;
    let mut context = Context::new(bits, channels);
    let mut pending: Vec<i32> = Vec::new();
    let mut frame_number = 0usize;
    let mut done = 0u64;
    let mut ended = false;
    while !ended {
        // Read a batch of whole blocks (the last one may be short).
        let mut blocks: Vec<FrameBuf> = Vec::with_capacity(batch);
        while blocks.len() < batch {
            while !ended && pending.len() < block * channels {
                progress.check()?;
                ended = reader.read(&mut pending)? == 0;
            }
            if pending.is_empty() {
                break;
            }
            let take = pending.len().min(block * channels);
            let samples: Vec<i32> = pending.drain(..take).collect();
            let mut buf = FrameBuf::with_size(channels, block).map_err(encode_error)?;
            buf.fill_interleaved(&samples).map_err(encode_error)?;
            context.fill_interleaved(&samples).map_err(encode_error)?;
            blocks.push(buf);
        }
        if blocks.is_empty() {
            break;
        }
        let frames = encode_batch(&config, &blocks, frame_number, &info, threads)?;
        frame_number += blocks.len();
        for frame in &frames {
            info.update_frame_info(frame);
            let mut sink = ByteSink::new();
            frame.write(&mut sink).map_err(encode_error)?;
            out.write_all(sink.as_slice())?;
            done += frame.block_size() as u64;
        }
        progress.report(done)?;
    }
    if frame_number == 0 {
        return Err(ConvertError::Decode("it holds no audio".into()));
    }
    info.set_md5_digest(&context.md5_digest());
    // A fixed-blocksize stream: every frame but the last has `block` samples, and
    // decoders count samples by frame number from the block size given here, which the
    // short last frame must not lower (the reference encoder does the same).
    info.set_block_sizes(block, block).map_err(encode_error)?;

    let mut sink = ByteSink::new();
    Stream::with_stream_info(info)
        .write(&mut sink)
        .map_err(encode_error)?;
    let header = sink.as_slice();
    if header.len() != HEADER_LEN {
        return Err(ConvertError::Encode(format!(
            "the stream header is {} bytes, not {HEADER_LEN}",
            header.len()
        )));
    }
    let mut out = out.into_inner().map_err(|e| e.into_error())?;
    out.seek(SeekFrom::Start(0))?;
    out.write_all(header)?;
    out.sync_all()?;
    Ok(())
}

/// Encodes `blocks` (frames `first`, `first + 1`…) on up to `threads` threads.
fn encode_batch(
    config: &Verified<config::Encoder>,
    blocks: &[FrameBuf],
    first: usize,
    info: &StreamInfo,
    threads: usize,
) -> Result<Vec<Frame>, ConvertError> {
    let per_thread = blocks.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let handles: Vec<_> = blocks
            .chunks(per_thread)
            .enumerate()
            .map(|(i, chunk)| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .enumerate()
                        .map(|(j, buf)| {
                            flacenc::encode_fixed_size_frame(
                                config,
                                buf,
                                first + i * per_thread + j,
                                info,
                            )
                            .map_err(encode_error)
                        })
                        .collect::<Result<Vec<_>, _>>()
                })
            })
            .collect();
        let mut frames = Vec::with_capacity(blocks.len());
        for handle in handles {
            frames.extend(
                handle
                    .join()
                    .map_err(|_| ConvertError::Encode("the encoder stopped".into()))??,
            );
        }
        Ok(frames)
    })
}
