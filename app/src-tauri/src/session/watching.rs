//! Staying in step with the Root Folder while the Library is open
//! (docs/spec/scanning.md, "Staying in step").
//!
//! The watcher's thread hands each change to the Library thread, which waits until the
//! path has been quiet for [`scan::watch::SETTLE_TIME`]. Settled paths are re-checked
//! by metadata ([`scan::refresh`]); changed Songs have their Tags read again, and
//! anything only matching can sort out (new, moved or deleted files) runs a full scan.
//! Nothing is done while the Library is busy scanning or reading Tags: the changes wait
//! until it is idle.

use std::time::Instant;

use opentransorma_core::scan::{self, watch};

use super::{Activity, Session, SessionEvent, State};

/// The open Library's watcher and the changes waiting to settle.
pub(super) struct Watching {
    _watcher: watch::RootWatcher,
    settle: watch::Settle,
}

impl Session {
    /// Starts watching the open Library's Root Folder, unless it is read-only.
    pub(super) fn start_watching(&mut self) {
        self.watching = None;
        let Some(library) = self.library() else {
            return;
        };
        if library.is_read_only() {
            return;
        }
        let (handle, epoch) = (self.handle.clone(), self.epoch);
        let started = watch::RootWatcher::start(library.root_folder(), move |change| {
            let _ = handle.send(move |s| s.changed(epoch, change));
        });
        match started {
            Ok(watcher) => {
                self.watching = Some(Watching {
                    _watcher: watcher,
                    settle: watch::Settle::default(),
                })
            }
            Err(e) => log::warn!("can't watch the Root Folder; changes show on Rescan: {e}"),
        }
    }

    fn changed(&mut self, epoch: u64, change: watch::Change) {
        if epoch != self.epoch {
            return;
        }
        if let Some(w) = &mut self.watching {
            w.settle.note(change, Instant::now(), watch::fingerprint);
        }
    }

    /// When changes may next have settled, if the Library is free to deal with them.
    pub(super) fn watch_due(&self) -> Option<Instant> {
        match &self.state {
            State::Open { activity, .. } if *activity == Activity::Idle => {
                self.watching.as_ref()?.settle.next_due()
            }
            _ => None,
        }
    }

    /// Deals with the changes that have settled by `now`.
    pub(super) fn settle_changes(&mut self, now: Instant) {
        if self.watch_due().is_none_or(|due| due > now) {
            return;
        }
        let Some(watching) = &mut self.watching else {
            return;
        };
        let settled = watching.settle.take_due(now, watch::fingerprint);
        if settled.is_empty() {
            return;
        }
        let Some(device_id) = self.device_id() else {
            return;
        };
        let Some(library) = self.library() else {
            return;
        };
        if library.is_read_only() {
            // The lease was lost: this device can't record anything any more.
            self.watching = None;
            return;
        }
        if settled.rescan {
            return self.rescan();
        }
        match scan::refresh(library, device_id, &settled.paths) {
            Ok(refresh) if refresh.needs_scan => self.rescan(),
            Ok(refresh) => {
                if refresh.updated > 0 {
                    self.emit(SessionEvent::SongsChanged);
                }
                if refresh.to_read > 0 {
                    self.read_tags_now();
                }
            }
            Err(e) => log::warn!("couldn't re-check changed files: {e}"),
        }
    }
}
