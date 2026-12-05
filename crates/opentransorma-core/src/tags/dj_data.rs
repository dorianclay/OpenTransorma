//! DJ Data: Tags written by DJ software, never cached, shown or changed.
//!
//! This is the one list, taken from the Tag editing spec
//! (docs/spec/tag-editing.md, "Never shown and never editable"). The Tag write guard
//! (#41) must use it too, so the two can't drift apart.
//!
//! The binary kinds on that list (ID3 `GEOB` frames whose description starts with
//! `Serato` and same-name GEOBs from other tools such as Mixed In Key, and `RVA2`
//! `SeratoGain`) never reach the tag cache because no binary frame does; the write
//! guard's fingerprint (`fingerprint.rs`) matches them here too.

/// The freeform MP4 atom namespace Serato writes base64 *text* under
/// (`----:com.serato.dj:*`).
const SERATO_MP4_MEAN: &str = "com.serato.dj";

/// The key prefix of Serato's Vorbis Comments (`SERATO_*`, any case). Serato uses the
/// same names elsewhere (e.g. ID3 `TXXX` descriptions), so it applies to any text key.
const SERATO_KEY_PREFIX: &str = "serato_";

/// The description prefix of Serato's ID3 `GEOB` frames (`Serato Markers2`…). Other
/// tools (e.g. Mixed In Key) write GEOBs under the same names, so any MIME type counts.
const SERATO_GEOB_PREFIX: &str = "Serato";

/// The identification of Serato's `RVA2` frame.
const SERATO_RVA2: &str = "SeratoGain";

/// An ID3 `GEOB` description that marks DJ Data.
pub(crate) fn is_dj_geob_description(description: &str) -> bool {
    description.starts_with(SERATO_GEOB_PREFIX)
}

/// An ID3 `RVA2` identification that marks DJ Data.
pub(crate) fn is_dj_rva2(identification: &str) -> bool {
    identification == SERATO_RVA2
}

/// A freeform MP4 atom's `mean` that marks DJ Data.
pub(crate) fn is_dj_mp4_mean(mean: &str) -> bool {
    mean.eq_ignore_ascii_case(SERATO_MP4_MEAN)
}

/// A text field name that marks DJ Data.
pub(crate) fn is_dj_text_key(key: &str) -> bool {
    key.get(..SERATO_KEY_PREFIX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(SERATO_KEY_PREFIX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_spec_list_and_nothing_else() {
        assert!(is_dj_mp4_mean("com.serato.dj"));
        assert!(!is_dj_mp4_mean("com.apple.iTunes"));
        assert!(is_dj_text_key("SERATO_MARKERS_V2"));
        assert!(is_dj_text_key("serato_overview"));
        assert!(!is_dj_text_key("STYLE"));
        assert!(!is_dj_text_key("SERATO"));
        assert!(!is_dj_text_key("COMMENT: Serato playlist"));
        assert!(!is_dj_text_key("é"));
        assert!(is_dj_geob_description("Serato Markers2"));
        assert!(is_dj_geob_description("Serato Overview"));
        assert!(!is_dj_geob_description("Mixed In Key Energy"));
        assert!(is_dj_rva2("SeratoGain"));
        assert!(!is_dj_rva2("track"));
    }
}
