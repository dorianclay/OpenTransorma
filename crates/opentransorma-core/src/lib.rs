//! The UI-agnostic core of OpenTransorma.
//!
//! Everything below the UI lives here: the Library Database, scanning, Tags,
//! content hashing, search and the audio engine (see `docs/spec/README.md`).
//! This crate must never depend on Tauri or any other UI framework.

/// The version of the core crate.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_manifest() {
        assert_eq!(version(), "0.1.0");
    }
}
