//! Why a file can't be imported, sorted into the few causes the Housekeeping Crate
//! explains in plain words (docs/spec/housekeeping-crate.md, "Unimportable files").
//!
//! The cause is what the user can act on; the detail is the reader's own message, kept
//! for the Crate's Details disclosure and the log.

use serde::{Deserialize, Serialize};

use crate::playback::PlayerError;

/// What kind of problem keeps a file out of the Library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnimportableCause {
    /// Not an audio file the app recognises (a document or picture with an audio
    /// extension, say).
    NotAudio,
    /// The file is empty: 0 bytes.
    Empty,
    /// The file's structure, audio or Tags are broken in a way neither the tag reader
    /// nor the player can read past.
    Damaged,
    /// Audio in a format or codec the app doesn't play.
    Unsupported,
    /// Protected by DRM (copy protection), such as old iTunes Store purchases.
    Protected,
}

impl UnimportableCause {
    /// As stored in `song.unimportable_cause`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotAudio => "not_audio",
            Self::Empty => "empty",
            Self::Damaged => "damaged",
            Self::Unsupported => "unsupported",
            Self::Protected => "protected",
        }
    }

    /// The inverse of [`Self::as_str`].
    pub fn parse(s: &str) -> Option<Self> {
        [
            Self::NotAudio,
            Self::Empty,
            Self::Damaged,
            Self::Unsupported,
            Self::Protected,
        ]
        .into_iter()
        .find(|c| c.as_str() == s)
    }
}

/// Why one file can't be imported: its cause, and the reader's technical message.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{detail}")]
pub struct Unimportable {
    pub cause: UnimportableCause,
    pub detail: String,
}

impl Unimportable {
    pub fn new(cause: UnimportableCause, detail: impl Into<String>) -> Self {
        Self {
            cause,
            detail: detail.into(),
        }
    }

    /// Why the player can't decode a file whose Tags were read (the decode check).
    pub(crate) fn from_player(e: &PlayerError) -> Self {
        let detail = e.to_string();
        let cause = match e {
            PlayerError::Unsupported(msg) => player_cause(msg),
            _ => UnimportableCause::Damaged,
        };
        Self { cause, detail }
    }
}

/// Sorts Symphonia's messages (`PlayerError::Unsupported` carries them as text).
fn player_cause(msg: &str) -> UnimportableCause {
    let msg = msg.to_ascii_lowercase();
    if msg.contains("no suitable format reader") {
        UnimportableCause::NotAudio
    } else if msg.contains("malformed stream") || msg.contains("id3v2") {
        // A broken container, or a tag broken in a way the player can't skip.
        UnimportableCause::Damaged
    } else if msg.contains("unsupported")
        || msg.contains("no audio track")
        || msg.contains("no audio codec")
    {
        UnimportableCause::Unsupported
    } else {
        UnimportableCause::Damaged
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn causes_round_trip_through_their_stored_names() {
        for cause in [
            UnimportableCause::NotAudio,
            UnimportableCause::Empty,
            UnimportableCause::Damaged,
            UnimportableCause::Unsupported,
            UnimportableCause::Protected,
        ] {
            assert_eq!(UnimportableCause::parse(cause.as_str()), Some(cause));
        }
        assert_eq!(UnimportableCause::parse("nonsense"), None);
    }

    #[test]
    fn the_players_messages_are_sorted_into_causes() {
        let cause =
            |msg: &str| Unimportable::from_player(&PlayerError::Unsupported(msg.into())).cause;
        assert_eq!(
            cause("unsupported feature: core (probe): no suitable format reader found"),
            UnimportableCause::NotAudio
        );
        assert_eq!(
            cause("malformed stream: mpa: invalid main_data_begin"),
            UnimportableCause::Damaged
        );
        assert_eq!(
            cause("unsupported feature: id3v2: unsupported ID3v2 version"),
            UnimportableCause::Damaged
        );
        assert_eq!(
            cause("unsupported feature: core (codec): unsupported codec"),
            UnimportableCause::Unsupported
        );
        assert_eq!(cause("no audio track"), UnimportableCause::Unsupported);
        assert_eq!(
            Unimportable::from_player(&PlayerError::Decode("bad packet".into())).cause,
            UnimportableCause::Damaged
        );
    }
}
