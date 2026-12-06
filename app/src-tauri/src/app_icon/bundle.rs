//! The bundled icons in `icons/` (listed in tauri.conf.json), generated from the art: the
//! default icon (a blue crate, no tile) as PNGs, `icon.icns` and `icon.ico`.
//!
//! To regenerate them after changing `icons/source/crate-icon.json` or the drawing:
//!
//! ```sh
//! cargo test -p opentransorma --lib app_icon::bundle::regenerate -- --ignored
//! ```
//!
//! `bundled_icons_are_up_to_date` fails until they are.

use super::art::{AppIconSettings, render};

/// A PNG of `rgba` (`size`×`size`).
pub fn png(rgba: &[u8], size: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, size, size);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    let mut writer = encoder.write_header().expect("writing to memory");
    writer.write_image_data(rgba).expect("writing to memory");
    writer.finish().expect("writing to memory");
    out
}

/// The icon as a PNG.
pub fn icon_png(settings: &AppIconSettings, size: u32) -> Vec<u8> {
    png(&render(settings, size), size)
}

#[cfg(test)]
/// The `.icns` entries: type and size in pixels. All PNG.
const ICNS: [(&[u8; 4], u32); 10] = [
    (b"icp4", 16),
    (b"icp5", 32),
    (b"ic07", 128),
    (b"ic08", 256),
    (b"ic09", 512),
    (b"ic10", 1024),
    (b"ic11", 32),
    (b"ic12", 64),
    (b"ic13", 256),
    (b"ic14", 512),
];

#[cfg(test)]
/// The `.ico` entries' sizes. All PNG.
const ICO: [u32; 6] = [16, 24, 32, 48, 64, 256];

#[cfg(test)]
/// The PNGs in `icons/`, by file name, and their sizes.
const PNGS: [(&str, u32); 14] = [
    ("32x32.png", 32),
    ("128x128.png", 128),
    ("128x128@2x.png", 256),
    ("icon.png", 512),
    ("Square30x30Logo.png", 30),
    ("Square44x44Logo.png", 44),
    ("Square71x71Logo.png", 71),
    ("Square89x89Logo.png", 89),
    ("Square107x107Logo.png", 107),
    ("Square142x142Logo.png", 142),
    ("Square150x150Logo.png", 150),
    ("Square284x284Logo.png", 284),
    ("Square310x310Logo.png", 310),
    ("StoreLogo.png", 50),
];

#[cfg(test)]
fn icns(settings: &AppIconSettings) -> Vec<u8> {
    let mut body = Vec::new();
    for (kind, size) in ICNS {
        let data = icon_png(settings, size);
        body.extend_from_slice(kind);
        body.extend_from_slice(&(data.len() as u32 + 8).to_be_bytes());
        body.extend_from_slice(&data);
    }
    let mut out = b"icns".to_vec();
    out.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

#[cfg(test)]
fn ico(settings: &AppIconSettings) -> Vec<u8> {
    let images: Vec<(u32, Vec<u8>)> = ICO.iter().map(|&s| (s, icon_png(settings, s))).collect();
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, data) in &images {
        let side = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &images {
        out.extend_from_slice(data);
    }
    out
}

#[cfg(test)]
/// Every bundled icon file: its name in `icons/` and its bytes.
pub fn bundled_icons() -> Vec<(&'static str, Vec<u8>)> {
    let settings = AppIconSettings::default();
    let mut files: Vec<(&'static str, Vec<u8>)> = PNGS
        .iter()
        .map(|&(name, size)| (name, icon_png(&settings, size)))
        .collect();
    files.push(("icon.icns", icns(&settings)));
    files.push(("icon.ico", ico(&settings)));
    files
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::path::PathBuf;

    use super::*;

    fn icons_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("icons")
    }

    /// A PNG's size and RGBA pixels.
    fn decode(data: &[u8]) -> (u32, u32, Vec<u8>) {
        let decoder = png::Decoder::new(Cursor::new(data));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        buf.truncate(info.buffer_size());
        (info.width, info.height, buf)
    }

    /// The PNGs inside an `.icns`, by type.
    fn icns_entries(data: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
        assert_eq!(&data[..4], b"icns");
        assert_eq!(
            u32::from_be_bytes(data[4..8].try_into().unwrap()) as usize,
            data.len()
        );
        let mut entries = Vec::new();
        let mut at = 8;
        while at < data.len() {
            let kind: [u8; 4] = data[at..at + 4].try_into().unwrap();
            let len = u32::from_be_bytes(data[at + 4..at + 8].try_into().unwrap()) as usize;
            entries.push((kind, data[at + 8..at + len].to_vec()));
            at += len;
        }
        entries
    }

    /// The PNGs inside an `.ico`, with the size each entry declares.
    fn ico_entries(data: &[u8]) -> Vec<(u32, Vec<u8>)> {
        let count = u16::from_le_bytes([data[4], data[5]]) as usize;
        (0..count)
            .map(|i| {
                let e = &data[6 + 16 * i..6 + 16 * (i + 1)];
                let side = if e[0] == 0 { 256 } else { u32::from(e[0]) };
                let len = u32::from_le_bytes(e[8..12].try_into().unwrap()) as usize;
                let at = u32::from_le_bytes(e[12..16].try_into().unwrap()) as usize;
                (side, data[at..at + len].to_vec())
            })
            .collect()
    }

    fn assert_is_icon(name: &str, png: &[u8], size: u32) {
        let (w, h, pixels) = decode(png);
        assert_eq!((w, h), (size, size), "{name}");
        assert!(
            pixels == render(&AppIconSettings::default(), size),
            "{name} ({size}px) isn't the icon the art draws: regenerate the bundled icons \
             (see app_icon/bundle.rs)"
        );
    }

    #[test]
    fn bundled_icons_are_up_to_date() {
        let dir = icons_dir();
        for (name, size) in PNGS {
            let png = std::fs::read(dir.join(name)).unwrap();
            assert_is_icon(name, &png, size);
        }
        let icns = std::fs::read(dir.join("icon.icns")).unwrap();
        let entries = icns_entries(&icns);
        assert_eq!(entries.len(), ICNS.len());
        for ((kind, png), (want, size)) in entries.iter().zip(ICNS) {
            assert_eq!(kind, want);
            assert_is_icon(
                &format!("icon.icns {}", String::from_utf8_lossy(kind)),
                png,
                size,
            );
        }
        let ico = std::fs::read(dir.join("icon.ico")).unwrap();
        let entries = ico_entries(&ico);
        assert_eq!(entries.iter().map(|e| e.0).collect::<Vec<_>>(), ICO);
        for (size, png) in &entries {
            assert_is_icon("icon.ico", png, *size);
        }
    }

    #[test]
    fn the_containers_read_back() {
        let settings = AppIconSettings::default();
        assert_eq!(icns_entries(&icns(&settings)).len(), ICNS.len());
        assert_eq!(ico_entries(&ico(&settings)).len(), ICO.len());
    }

    /// Writes the bundled icons. Run by hand (see the module's docs).
    #[test]
    #[ignore = "writes icons/; run by hand to regenerate them"]
    fn regenerate() {
        let dir = icons_dir();
        for (name, bytes) in bundled_icons() {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
    }
}
