//! Reading the text of `.m3u` and `.m3u8` files.
//!
//! Both extensions are read the same way: a UTF-8 byte-order mark is dropped, and a
//! file that isn't valid UTF-8 is read as Windows-1252, the legacy 8-bit encoding that
//! Winamp, Windows Media Player and older DJ software write `.m3u` files in. (An `.m3u8`
//! is UTF-8 by definition, but a mislabelled one is better read than refused.) Lines end
//! in LF, CRLF or a lone CR. Blank lines and lines starting with `#` (`#EXTM3U`,
//! `#EXTINF:…`, `#PLAYLIST:…` and any other directive or comment) are not entries.

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

/// A playlist file's bytes as text.
pub(crate) fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|&b| windows_1252(b)).collect(),
    }
}

/// Whether a playlist file's text says this app exported it: a line that is exactly
/// [`EXPORT_MARKER`](crate::playlists::EXPORT_MARKER).
pub(crate) fn is_exported(text: &str) -> bool {
    text.split(['\n', '\r'])
        .any(|line| line.trim() == crate::playlists::EXPORT_MARKER)
}

/// The entries of a playlist file, in order, as written (surrounding whitespace
/// trimmed).
pub(crate) fn entries(text: &str) -> Vec<String> {
    text.split(['\n', '\r'])
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

/// One Windows-1252 byte as a character. The five bytes the code page leaves undefined
/// map to the C1 control of the same value, as in the WHATWG Encoding Standard.
fn windows_1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '\u{20AC}', '\u{81}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{8D}',
        '\u{017D}', '\u{8F}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}',
        '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}',
        '\u{9D}', '\u{017E}', '\u{0178}',
    ];
    match b {
        0x80..=0x9F => HIGH[usize::from(b - 0x80)],
        _ => char::from(b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_with_a_byte_order_mark() {
        assert_eq!(decode(b"\xEF\xBB\xBFCaf\xC3\xA9.mp3"), "Café.mp3");
    }

    #[test]
    fn invalid_utf8_is_read_as_windows_1252() {
        // "Café – Live.mp3" as Windows-1252: é = 0xE9, en dash = 0x96.
        assert_eq!(decode(b"Caf\xE9 \x96 Live.mp3"), "Café – Live.mp3");
        assert_eq!(decode(b"\x80\x81\xFF"), "€\u{81}ÿ");
    }

    #[test]
    fn comments_directives_and_blank_lines_are_not_entries() {
        let text = "#EXTM3U\r\n#PLAYLIST:Mix\r\n#EXTINF:215,Artist - Title\r\n\
                    a.mp3\r\n\r\n  b.flac  \n#EXTGRP:x\rc.m4a\n";
        assert_eq!(entries(text), ["a.mp3", "b.flac", "c.m4a"]);
    }

    #[test]
    fn an_empty_file_has_no_entries() {
        assert!(entries(&decode(b"")).is_empty());
        assert!(entries("#EXTM3U\n").is_empty());
    }
}
