//! macOS: IOKit's system power notifications (Apple's Technical Q&A QA1340), on a run
//! loop on a thread of its own. `kIOMessageSystemWillSleep` waits for
//! `IOAllowPowerChange` (up to 30 s), which is sent once the hook returns.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

use super::OnSleep;

/// `io_connect_t`, `io_object_t`: Mach ports.
type MachPort = u32;
type PowerCallback = extern "C" fn(*mut c_void, MachPort, u32, *mut c_void);

/// `iokit_common_msg(0x270)` and `iokit_common_msg(0x280)` (IOKit/IOMessage.h).
const CAN_SYSTEM_SLEEP: u32 = 0xE000_0270;
const SYSTEM_WILL_SLEEP: u32 = 0xE000_0280;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IORegisterForSystemPower(
        refcon: *mut c_void,
        port: *mut *mut c_void,
        callback: PowerCallback,
        notifier: *mut MachPort,
    ) -> MachPort;
    fn IONotificationPortGetRunLoopSource(port: *mut c_void) -> *mut c_void;
    fn IOAllowPowerChange(root_port: MachPort, notification_id: isize) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: *const c_void;
    fn CFRunLoopGetCurrent() -> *mut c_void;
    fn CFRunLoopAddSource(run_loop: *mut c_void, source: *mut c_void, mode: *const c_void);
    fn CFRunLoopRun();
}

struct Hook {
    /// The root power domain's port, for `IOAllowPowerChange`.
    root_port: AtomicU32,
    on_sleep: OnSleep,
}

pub fn watch(on_sleep: OnSleep) {
    let spawned = std::thread::Builder::new()
        .name("sleep-watch".into())
        .spawn(move || {
            // Lives as long as the app: the registration is never undone.
            let hook: &'static Hook = Box::leak(Box::new(Hook {
                root_port: AtomicU32::new(0),
                on_sleep,
            }));
            let mut port = std::ptr::null_mut();
            let mut notifier = 0;
            // SAFETY: `hook` outlives the registration, and `power_changed` matches
            // IOServiceInterestCallback.
            let root_port = unsafe {
                IORegisterForSystemPower(
                    std::ptr::from_ref(hook).cast_mut().cast(),
                    &mut port,
                    power_changed,
                    &mut notifier,
                )
            };
            if root_port == 0 {
                return log::warn!("not publishing before sleep: IORegisterForSystemPower failed");
            }
            hook.root_port.store(root_port, Ordering::SeqCst);
            // SAFETY: `port` is the notification port just made; this thread's run
            // loop delivers its messages, and runs until the app exits.
            unsafe {
                CFRunLoopAddSource(
                    CFRunLoopGetCurrent(),
                    IONotificationPortGetRunLoopSource(port),
                    kCFRunLoopDefaultMode,
                );
                CFRunLoopRun();
            }
        });
    if let Err(e) = spawned {
        log::warn!("not publishing before sleep: {e}");
    }
}

extern "C" fn power_changed(
    refcon: *mut c_void,
    _service: MachPort,
    message: u32,
    argument: *mut c_void,
) {
    // SAFETY: `refcon` is the leaked `Hook` given at registration.
    let hook = unsafe { &*refcon.cast::<Hook>() };
    let allow = || {
        let root_port = hook.root_port.load(Ordering::SeqCst);
        // SAFETY: the argument of these two messages is the notification id.
        unsafe { IOAllowPowerChange(root_port, argument as isize) };
    };
    match message {
        CAN_SYSTEM_SLEEP => allow(),
        SYSTEM_WILL_SLEEP => {
            (hook.on_sleep)();
            allow();
        }
        _ => {}
    }
}
