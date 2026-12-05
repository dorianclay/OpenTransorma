//! The command behind the Search UI: Songs, Artists and Albums matching what the user
//! typed, and "did you mean" when nothing does (docs/spec/search.md).
//!
//! Searches run on the Library thread like every other Library command. The search box
//! asks again on (almost) every keystroke, and the Library thread can be busy for a
//! moment (reading Tags, say), so requests can pile up behind it: a request marked
//! `latestOnly` is skipped there if a newer one has arrived since, and answers `None`.

use std::sync::atomic::{AtomicU64, Ordering};

use opentransorma_core::library::songs::{self, SongRow};
use opentransorma_core::search::{self, AlbumMatch, ArtistMatch, Matches};
use serde::{Deserialize, Serialize};

use crate::{Shared, blocking, err};

/// How many of each kind of result to return.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    songs: usize,
    artists: usize,
    albums: usize,
}

/// What a search found.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchView {
    /// Best first, whatever their status: Missing and unimportable Songs are found
    /// too, and the UI marks them.
    songs: Vec<SongRow>,
    more_songs: bool,
    artists: Matches<ArtistMatch>,
    albums: Matches<AlbumMatch>,
    /// When nothing matched: a respelt query that finds something.
    suggestion: Option<String>,
}

/// Which `latestOnly` request is the newest.
#[derive(Debug, Default)]
pub(crate) struct Latest(AtomicU64);

impl Latest {
    pub(crate) const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    /// Records a new request and returns its ticket.
    pub(crate) fn arrive(&self) -> u64 {
        self.0.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Whether no request has arrived since the one holding `ticket`.
    pub(crate) fn is_newest(&self, ticket: u64) -> bool {
        self.0.load(Ordering::SeqCst) == ticket
    }
}

static LATEST: Latest = Latest::new();

/// Searches the open Library. `None` if `latest_only` and a newer such search arrived
/// before this one could run.
#[tauri::command]
pub async fn search_library(
    query: String,
    limits: Limits,
    latest_only: bool,
    state: Shared<'_>,
) -> Result<Option<SearchView>, String> {
    let ticket = latest_only.then(|| LATEST.arrive());
    let library = state.library.clone();
    blocking(move || {
        library
            .with_library(move |library| {
                if ticket.is_some_and(|t| !LATEST.is_newest(t)) {
                    return Ok(None);
                }
                let found = search::search(library, &query, limits.songs)?;
                let mut rows = Vec::with_capacity(found.songs.len());
                for id in found.songs {
                    rows.extend(songs::song(library, id)?);
                }
                Ok(Some(SearchView {
                    songs: rows,
                    more_songs: found.more,
                    artists: search::artists(library, &query, limits.artists)?,
                    albums: search::albums(library, &query, limits.albums)?,
                    suggestion: found.suggestion,
                }))
            })
            .map_err(err)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_request_is_newest() {
        let latest = Latest::default();
        let first = latest.arrive();
        assert!(latest.is_newest(first));
        let second = latest.arrive();
        assert!(!latest.is_newest(first), "superseded");
        assert!(latest.is_newest(second));
    }
}
