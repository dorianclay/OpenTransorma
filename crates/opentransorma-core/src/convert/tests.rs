//! Converting generated audio: WAV files are synthesized here (never real music), then
//! converted and decoded again.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::*;
use crate::tags::write::{TagEdit, write_tags};

/// A noisy two-tone signal at `bits` bits (right-aligned), with full-scale peaks, so
/// that every predictor and the extremes are exercised. Deterministic.
fn signal(frames: usize, channels: usize, bits: u32, rate: u32) -> Vec<i32> {
    let max = (1i64 << (bits - 1)) - 1;
    let min = -(1i64 << (bits - 1));
    let mut seed = 0x2545_f491_u32;
    let mut out = Vec::with_capacity(frames * channels);
    for n in 0..frames {
        for c in 0..channels {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = f64::from(seed >> 8) / f64::from(1u32 << 24) - 0.5;
            let t = n as f64 / f64::from(rate);
            let tone = (t * 440.0 * (c + 1) as f64 * std::f64::consts::TAU).sin() * 0.6
                + (t * 3_000.0 * std::f64::consts::TAU).sin() * 0.2
                + noise * 0.1;
            let mut v = (tone * max as f64).round() as i64;
            if n % 997 == 0 {
                v = if c % 2 == 0 { max } else { min };
            }
            out.push(v.clamp(min, max) as i32);
        }
    }
    out
}

/// Writes integer PCM as a WAV file (8-bit unsigned, 16/24/32-bit signed).
fn write_wav(path: &Path, rate: u32, channels: usize, bits: u32, samples: &[i32]) {
    let bytes = bits.div_ceil(8) as usize;
    let mut data = Vec::with_capacity(samples.len() * bytes);
    for s in samples {
        if bits == 8 {
            data.push((*s + 128) as u8);
        } else {
            data.extend_from_slice(&s.to_le_bytes()[..bytes]);
        }
    }
    write_riff(path, 1, rate, channels, bits, &data);
}

/// Writes 32-bit float PCM as a WAV file.
fn write_float_wav(path: &Path, rate: u32, channels: usize, samples: &[f32]) {
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    write_riff(path, 3, rate, channels, 32, &data);
}

fn write_riff(path: &Path, tag: u16, rate: u32, channels: usize, bits: u32, data: &[u8]) {
    let block = channels as u32 * bits.div_ceil(8);
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&tag.to_le_bytes());
    fmt.extend_from_slice(&(channels as u16).to_le_bytes());
    fmt.extend_from_slice(&rate.to_le_bytes());
    fmt.extend_from_slice(&(rate * block).to_le_bytes());
    fmt.extend_from_slice(&(block as u16).to_le_bytes());
    fmt.extend_from_slice(&(bits as u16).to_le_bytes());
    if tag != 1 {
        fmt.extend_from_slice(&0u16.to_le_bytes());
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    let size = 4 + 8 + fmt.len() + 8 + data.len() + data.len() % 2;
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&(fmt.len() as u32).to_le_bytes());
    out.extend_from_slice(&fmt);
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
    std::fs::write(path, out).unwrap();
}

/// Every sample of a file, as the converter reads it.
fn decode(path: &Path) -> (Vec<i32>, u32, usize, u32) {
    let mut reader = pcm::PcmReader::open(path).unwrap();
    let mut out = Vec::new();
    while reader.read(&mut out).unwrap() > 0 {}
    (out, reader.rate, reader.channels, reader.bits)
}

fn convert_plain(source: &Path, dest: &Path, format: Format) -> Converted {
    convert(
        source,
        dest,
        format,
        Settings::default(),
        Control::default(),
    )
    .unwrap()
}

fn png() -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../app/src-tauri/icons/32x32.png"))
        .unwrap()
}

/// A WAV with Tags (ID3 in the WAV) and a front cover.
fn tagged_wav(dir: &Path) -> PathBuf {
    let path = dir.join("tagged.wav");
    write_wav(&path, 44_100, 2, 16, &signal(44_100 / 2, 2, 16, 44_100));
    let set = |f: &str, v: &[&str]| FieldEdit::set(f, v);
    write_tags(
        &path,
        &TagEdit {
            fields: vec![
                set("TITLE", &["Night Drive"]),
                set("ARTIST", &["Ada", "Grace"]),
                set("ALBUM", &["Synthetic"]),
                set("ALBUMARTIST", &["Ada"]),
                set("DATE", &["2024"]),
                set("TRACKNUMBER", &["3"]),
                set("GENRE", &["Electronic"]),
                set("COMPOSER", &["Lovelace"]),
                set("STYLE", &["Synthwave"]),
            ],
            cover: Some(CoverEdit::Replace(png())),
        },
    )
    .unwrap();
    path
}

fn tags_of(path: &Path) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for v in crate::tags::read_file(path).unwrap().values {
        map.entry(v.field).or_default().push(v.value);
    }
    map
}

fn assert_tags_carried(path: &Path) {
    let tags = tags_of(path);
    let get = |f: &str| tags.get(f).cloned().unwrap_or_default();
    assert_eq!(get("TITLE"), ["Night Drive"]);
    assert_eq!(get("ARTIST"), ["Ada", "Grace"]);
    assert_eq!(get("ALBUM"), ["Synthetic"]);
    assert_eq!(get("ALBUMARTIST"), ["Ada"]);
    assert_eq!(get("DATE"), ["2024"]);
    assert_eq!(get("TRACKNUMBER"), ["3"]);
    assert_eq!(get("GENRE"), ["Electronic"]);
    assert_eq!(get("COMPOSER"), ["Lovelace"]);
    assert_eq!(get("STYLE"), ["Synthwave"]);
    assert_eq!(front_cover(path), Some(png()), "the cover");
}

#[test]
fn flac_round_trips_bit_exact() {
    let dir = tempfile::tempdir().unwrap();
    // (rate, channels, bits, frames): an odd length, so the last frame is short.
    let cases = [
        (44_100, 2, 16, 44_100 + 123),
        (96_000, 1, 24, 30_011),
        (48_000, 2, 8, 9_000),
        (22_050, 6, 16, 5_000),
    ];
    for (rate, channels, bits, frames) in cases {
        let samples = signal(frames, channels, bits, rate);
        let wav = dir.path().join(format!("s{rate}-{channels}-{bits}.wav"));
        write_wav(&wav, rate, channels, bits, &samples);
        let before = std::fs::read(&wav).unwrap();
        let flac = wav.with_extension("flac");
        let converted = convert_plain(&wav, &flac, Format::Flac);
        assert!(converted.notes.is_empty(), "{:?}", converted.notes);
        assert_eq!(
            std::fs::read(&wav).unwrap(),
            before,
            "the source is untouched"
        );

        let (decoded, got_rate, got_channels, got_bits) = decode(&flac);
        assert_eq!((got_rate, got_channels, got_bits), (rate, channels, bits));
        assert_eq!(decoded.len(), samples.len(), "{rate} Hz, {bits} bits");
        assert!(
            decoded == samples,
            "{rate} Hz, {bits} bits: the samples differ"
        );
        let props = crate::tags::read_file(&flac).unwrap().properties;
        assert_eq!(props.codec.as_deref(), Some("FLAC"));
        assert_eq!(props.sample_rate, Some(rate));
        assert_eq!(props.bit_depth, Some(bits as u8));
    }
}

#[test]
fn float_audio_becomes_24_bit_flac_with_a_note() {
    let dir = tempfile::tempdir().unwrap();
    let floats: Vec<f32> = signal(10_000, 2, 24, 48_000)
        .iter()
        .map(|s| *s as f32 / 8_388_608.0)
        .chain([1.5, -1.5]) // beyond full scale: clipped
        .collect();
    let wav = dir.path().join("float.wav");
    write_float_wav(&wav, 48_000, 2, &floats);
    let flac = dir.path().join("float.flac");
    let converted = convert_plain(&wav, &flac, Format::Flac);
    assert_eq!(
        converted.notes,
        ["Its floating-point audio is stored as 24-bit FLAC."]
    );
    let (decoded, _, _, bits) = decode(&flac);
    assert_eq!(bits, 24);
    let expected: Vec<i32> = floats
        .iter()
        .map(|s| {
            (f64::from(*s) * 8_388_608.0)
                .round()
                .clamp(-8_388_608.0, 8_388_607.0) as i32
        })
        .collect();
    assert!(decoded == expected);
}

#[test]
fn audio_flac_cant_hold_is_refused_and_nothing_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("deep.wav");
    write_wav(&wav, 44_100, 2, 32, &signal(2_000, 2, 32, 44_100));
    let flac = dir.path().join("deep.flac");
    let err = convert(
        &wav,
        &flac,
        Format::Flac,
        Settings::default(),
        Control::default(),
    )
    .unwrap_err();
    assert!(matches!(err, ConvertError::Unsuitable(_)), "{err}");
    assert!(!flac.exists());
}

#[test]
fn tags_and_cover_are_carried_to_flac() {
    let dir = tempfile::tempdir().unwrap();
    let wav = tagged_wav(dir.path());
    let flac = dir.path().join("tagged.flac");
    let converted = convert_plain(&wav, &flac, Format::Flac);
    assert!(converted.notes.is_empty(), "{:?}", converted.notes);
    assert_tags_carried(&flac);
}

#[test]
fn a_riff_year_and_an_id3_bpm_take_their_common_names() {
    let tags = crate::tags::FileTags {
        values: vec![
            crate::tags::TagValue {
                field: "YEAR".into(),
                value: "1999".into(),
            },
            crate::tags::TagValue {
                field: "TBPM".into(),
                value: "120".into(),
            },
            crate::tags::TagValue {
                field: "ITUNSMPB".into(),
                value: "technical".into(),
            },
            crate::tags::TagValue {
                field: "TITLE".into(),
                value: "  ".into(),
            },
        ],
        ..Default::default()
    };
    let fields: Vec<(String, Vec<String>)> = fields_of(&tags)
        .into_iter()
        .map(|f| (f.field, f.values))
        .collect();
    assert_eq!(
        fields,
        [
            ("DATE".to_owned(), vec!["1999".to_owned()]),
            ("BPM".to_owned(), vec!["120".to_owned()])
        ]
    );
}

#[test]
fn cancelling_stops_and_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("long.wav");
    write_wav(&wav, 44_100, 2, 16, &signal(200_000, 2, 16, 44_100));
    let flac = dir.path().join("long.flac");
    let cancel = AtomicBool::new(true);
    let err = convert(
        &wav,
        &flac,
        Format::Flac,
        Settings::default(),
        Control {
            cancel: Some(&cancel),
            progress: None,
        },
    )
    .unwrap_err();
    assert!(matches!(err, ConvertError::Cancelled));
    assert!(!flac.exists());
}

#[test]
fn progress_is_reported_up_to_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("p.wav");
    write_wav(&wav, 44_100, 2, 16, &signal(300_000, 2, 16, 44_100));
    let seen = std::sync::Mutex::new(Vec::new());
    let report = |f: f64| seen.lock().unwrap().push(f);
    convert(
        &wav,
        &dir.path().join("p.flac"),
        Format::Flac,
        Settings::default(),
        Control {
            cancel: None,
            progress: Some(&report),
        },
    )
    .unwrap();
    let seen = seen.into_inner().unwrap();
    assert!(seen.len() > 1);
    assert!(seen.windows(2).all(|w| w[0] < w[1]));
    assert_eq!(seen.last(), Some(&1.0));
}

#[test]
fn an_existing_file_is_never_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("a.wav");
    write_wav(&wav, 44_100, 1, 16, &signal(1_000, 1, 16, 44_100));
    let taken = dir.path().join("a.flac");
    std::fs::write(&taken, b"mine").unwrap();
    assert!(
        convert(
            &wav,
            &taken,
            Format::Flac,
            Settings::default(),
            Control::default()
        )
        .is_err()
    );
    assert_eq!(std::fs::read(&taken).unwrap(), b"mine");
}

#[test]
fn only_lossless_files_are_offered_formats_other_than_their_own() {
    assert!(targets_for(Some("MP3")).is_empty());
    assert!(targets_for(Some("AAC")).is_empty());
    assert!(targets_for(None).is_empty());
    assert!(targets_for(Some("PCM")).contains(&Format::Flac));
    assert!(!targets_for(Some("FLAC")).contains(&Format::Flac));
    assert_eq!(
        targets_for(Some("PCM")).contains(&Format::Aac),
        cfg!(any(target_os = "macos", windows))
    );
    assert_eq!(
        targets_for(Some("FLAC")).contains(&Format::Alac),
        cfg!(target_os = "macos")
    );
    assert!(!targets_for(Some("ALAC")).contains(&Format::Alac));
    assert!(is_uncompressed(Some("PCM")));
    assert_eq!(aac_bit_rates().is_empty(), !Format::Aac.is_available());
    for f in Format::ALL {
        assert_eq!(Format::parse(f.id()), Some(f));
    }
}

#[test]
fn windows_aac_gets_a_rate_and_bit_rate_its_encoder_takes() {
    let plan = WindowsAac::plan(44_100, 256);
    assert_eq!((plan.rate, plan.kbps), (44_100, 192));
    assert_eq!(plan.notes.len(), 1);
    assert_eq!(WindowsAac::plan(48_000, 160).notes, Vec::<String>::new());
    assert_eq!(WindowsAac::plan(88_200, 128).rate, 44_100);
    assert_eq!(WindowsAac::plan(96_000, 128).rate, 48_000);
    assert_eq!(WindowsAac::plan(32_000, 64).kbps, 96);
}

#[test]
fn samples_for_windows_aac_are_16_bit_at_its_rate() {
    assert_eq!(requantize_16(0x7f_ffff, 24), i16::MAX);
    assert_eq!(requantize_16(-0x80_0000, 24), i16::MIN);
    assert_eq!(requantize_16(0x100, 24), 1);
    assert_eq!(requantize_16(-3, 16), -3);
    assert_eq!(requantize_16(-128, 8), i16::MIN);

    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("hi.wav");
    let frames = 96_000;
    write_wav(&wav, 96_000, 2, 24, &signal(frames, 2, 24, 96_000));
    let mut reader = pcm::PcmReader::open(&wav).unwrap();
    let mut progress = Progress::new(Control::default(), reader.frames);
    let mut got = 0usize;
    encode_16(&mut reader, 48_000, &mut progress, &mut |s| {
        got += s.len();
        Ok(())
    })
    .unwrap();
    let out_frames = got / 2;
    assert!(out_frames.abs_diff(frames / 2) <= 2, "{out_frames}");
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    /// Decodes a file as the player does (encoder delay and padding trimmed); returns
    /// its frames and rate.
    fn played_frames(path: &Path) -> (usize, u32) {
        let mut decoder = crate::playback::decode::Decoder::open(path).unwrap();
        let mut out = Vec::new();
        let mut format = None;
        while let Some(f) = decoder.next_chunk(&mut out).unwrap() {
            format = Some(f);
        }
        let format = format.unwrap();
        (out.len() / format.channels, format.rate)
    }

    #[test]
    fn aac_decodes_and_lasts_as_long_as_the_source() {
        let dir = tempfile::tempdir().unwrap();
        let wav = tagged_wav(dir.path());
        let m4a = dir.path().join("tagged.m4a");
        let converted = convert(
            &wav,
            &m4a,
            Format::Aac,
            Settings { aac_kbps: 192 },
            Control::default(),
        )
        .unwrap();
        assert!(converted.notes.is_empty(), "{:?}", converted.notes);
        let props = crate::tags::read_file(&m4a).unwrap().properties;
        assert_eq!(props.codec.as_deref(), Some("AAC"));
        assert_eq!(props.sample_rate, Some(44_100));
        assert_eq!(props.channels, Some(2));
        let (frames, rate) = played_frames(&m4a);
        assert_eq!(rate, 44_100);
        let source = 44_100 / 2;
        assert!(
            frames.abs_diff(source) <= 44_100 / 50,
            "{frames} frames, not about {source}"
        );
        assert_tags_carried(&m4a);
    }

    #[test]
    fn aac_above_48_khz_is_resampled_with_a_note() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("hi.wav");
        write_wav(&wav, 96_000, 1, 24, &signal(48_000, 1, 24, 96_000));
        let m4a = dir.path().join("hi.m4a");
        let converted = convert_plain(&wav, &m4a, Format::Aac);
        assert_eq!(converted.notes.len(), 1, "{:?}", converted.notes);
        let (frames, rate) = played_frames(&m4a);
        assert_eq!(rate, 48_000);
        assert!(frames.abs_diff(24_000) <= 48_000 / 50, "{frames}");
    }

    #[test]
    fn alac_round_trips_bit_exact() {
        let dir = tempfile::tempdir().unwrap();
        for (rate, channels, bits) in [(44_100, 2, 16), (96_000, 1, 24)] {
            let samples = signal(20_011, channels, bits, rate);
            let wav = dir.path().join(format!("a{bits}.wav"));
            write_wav(&wav, rate, channels, bits, &samples);
            let m4a = wav.with_extension("m4a");
            let converted = convert_plain(&wav, &m4a, Format::Alac);
            assert!(converted.notes.is_empty(), "{:?}", converted.notes);
            let (decoded, got_rate, got_channels, got_bits) = decode(&m4a);
            assert_eq!((got_rate, got_channels, got_bits), (rate, channels, bits));
            assert_eq!(decoded.len(), samples.len());
            assert!(decoded == samples, "{bits}-bit ALAC differs");
            assert_eq!(
                crate::tags::read_file(&m4a)
                    .unwrap()
                    .properties
                    .codec
                    .as_deref(),
                Some("ALAC")
            );
        }
    }

    #[test]
    fn tags_and_cover_are_carried_to_alac() {
        let dir = tempfile::tempdir().unwrap();
        let wav = tagged_wav(dir.path());
        let m4a = dir.path().join("tagged.m4a");
        let converted = convert_plain(&wav, &m4a, Format::Alac);
        assert!(converted.notes.is_empty(), "{:?}", converted.notes);
        assert_tags_carried(&m4a);
    }

    #[test]
    fn flac_converts_to_alac() {
        let dir = tempfile::tempdir().unwrap();
        let samples = signal(10_000, 2, 16, 44_100);
        let wav = dir.path().join("x.wav");
        write_wav(&wav, 44_100, 2, 16, &samples);
        let flac = dir.path().join("x.flac");
        convert_plain(&wav, &flac, Format::Flac);
        let m4a = dir.path().join("x.m4a");
        convert_plain(&flac, &m4a, Format::Alac);
        assert!(decode(&m4a).0 == samples);
    }
}
