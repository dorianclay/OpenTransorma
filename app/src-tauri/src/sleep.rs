//! Publishing the Snapshot before the computer sleeps (docs/spec/library-database.md,
//! "When to publish").
//!
//! Tauri doesn't report system sleep, so each OS's notice is caught natively, on a
//! thread that is never the UI thread. On the notice, [`before_sleep`] asks the Library
//! thread to publish if there are unpublished changes, and holds the notice for up to
//! [`WAIT`] so the OS puts off sleeping until the publish is done:
//!
//! - macOS: IOKit's `IORegisterForSystemPower`, on a run loop of its own;
//!   `kIOMessageSystemWillSleep` is acknowledged once publishing is done (the system
//!   waits up to 30 s for that).
//! - Windows: a `PowerRegisterSuspendResumeNotification` callback for `PBT_APMSUSPEND`
//!   (Windows allows it about 2 s, then sleeps anyway).
//! - Linux: logind's `PrepareForSleep`, with a "delay" sleep inhibitor held while awake
//!   (logind waits for it up to `InhibitDelayMaxSec`, 5 s by default). Without a
//!   system bus or logind the hook logs why and does nothing.
//!
//! Elsewhere, and whenever the OS doesn't wait long enough, the ~10-minute timer and
//! publishing on quit still cover it. A publish cut short by sleep is harmless: the
//! Snapshot is replaced by an atomic rename, so the previous one stays until then.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;
use std::time::Duration;

use opentransorma_core::library::{LibraryError, PublishOutcome};

use crate::session::LibraryHandle;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// How long a sleep notice is held for the publish to finish.
pub const WAIT: Duration = Duration::from_secs(5);

/// What the OS hook runs when the computer is about to sleep. It returns once the
/// computer may sleep.
type OnSleep = Box<dyn Fn() + Send + Sync>;

/// What [`before_sleep`] did.
#[derive(Debug)]
pub enum BeforeSleep {
    /// No Library open for changes, or nothing unpublished.
    NothingToPublish,
    /// Publishing ran, with this outcome.
    Ran(PublishOutcome),
    Failed(LibraryError),
    /// The Library thread was busy: it publishes when it gets to the request, perhaps
    /// after waking up.
    TimedOut,
    /// The Library thread has stopped.
    Gone,
}

/// Starts watching for system sleep, publishing the open Library before it.
pub fn watch(library: LibraryHandle) {
    let on_sleep: OnSleep = Box::new(move || {
        // Runs on an OS thread that can't unwind: never let a panic reach it.
        match catch_unwind(AssertUnwindSafe(|| before_sleep(&library, WAIT))) {
            Ok(BeforeSleep::TimedOut) => {
                log::warn!("sleeping before the Library could publish")
            }
            Ok(BeforeSleep::Failed(e)) => log::warn!("couldn't publish before sleep: {e}"),
            Ok(BeforeSleep::Ran(PublishOutcome::Diverged(_))) => {
                log::warn!("not published before sleep: the Snapshot diverged")
            }
            Ok(BeforeSleep::Ran(PublishOutcome::LeaseLost(holder))) => log::warn!(
                "not published before sleep: {} holds the lease",
                holder.device_name
            ),
            Ok(_) => {}
            Err(_) => log::warn!("publishing before sleep panicked"),
        }
    });
    #[cfg(target_os = "linux")]
    linux::watch(on_sleep);
    #[cfg(target_os = "macos")]
    macos::watch(on_sleep);
    #[cfg(windows)]
    windows::watch(on_sleep);
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    drop(on_sleep);
}

/// Asks the Library thread to publish if there are unpublished changes, and waits up
/// to `wait` for it. Never call it from the UI thread or the Library thread.
pub fn before_sleep(library: &LibraryHandle, wait: Duration) -> BeforeSleep {
    let (tx, rx) = mpsc::sync_channel(1);
    let sent = library.send(move |s| {
        let _ = tx.send(s.publish_pending());
    });
    if sent.is_err() {
        return BeforeSleep::Gone;
    }
    match rx.recv_timeout(wait) {
        Ok(None) => BeforeSleep::NothingToPublish,
        Ok(Some(Ok(outcome))) => BeforeSleep::Ran(outcome),
        Ok(Some(Err(e))) => BeforeSleep::Failed(e),
        Err(mpsc::RecvTimeoutError::Timeout) => BeforeSleep::TimedOut,
        Err(mpsc::RecvTimeoutError::Disconnected) => BeforeSleep::Gone,
    }
}

#[cfg(test)]
mod tests;
