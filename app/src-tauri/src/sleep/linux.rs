//! Linux: logind's `PrepareForSleep` signal on the system bus. While awake the app holds
//! a "delay" sleep inhibitor, so logind waits (up to `InhibitDelayMaxSec`) for it to be
//! let go: after the hook returns. It is taken again on waking.

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedFd;

use super::OnSleep;

pub fn watch(on_sleep: OnSleep) {
    let spawned = std::thread::Builder::new()
        .name("sleep-watch".into())
        .spawn(move || {
            if let Err(e) = run(&on_sleep) {
                log::warn!("not publishing before sleep: {e}");
            }
        });
    if let Err(e) = spawned {
        log::warn!("not publishing before sleep: {e}");
    }
}

fn run(on_sleep: &OnSleep) -> zbus::Result<()> {
    let bus = Connection::system()?;
    let logind = Proxy::new(
        &bus,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    // Listen first, so no signal is missed once the inhibitor is held.
    let signals = logind.receive_signal("PrepareForSleep")?;
    let mut inhibitor = Some(inhibit(&logind)?);
    for signal in signals {
        let going_to_sleep: bool = signal.body().deserialize()?;
        if going_to_sleep {
            on_sleep();
            // Closing the file descriptor lets sleep go ahead.
            drop(inhibitor.take());
        } else if inhibitor.is_none() {
            match inhibit(&logind) {
                Ok(fd) => inhibitor = Some(fd),
                Err(e) => log::warn!("couldn't delay the next sleep: {e}"),
            }
        }
    }
    Ok(())
}

/// Takes a sleep inhibitor: logind delays sleep until its file descriptor is closed.
fn inhibit(logind: &Proxy<'_>) -> zbus::Result<OwnedFd> {
    logind.call(
        "Inhibit",
        &(
            "sleep",
            "OpenTransorma",
            "Publishing the Library before sleep",
            "delay",
        ),
    )
}
