//! Windows: a suspend/resume callback registered with
//! `PowerRegisterSuspendResumeNotification`, which Windows calls on a thread of its
//! own. `PBT_APMSUSPEND` is held until the hook returns (Windows allows about 2 s).

use std::ffi::c_void;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Power::{
    DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, PowerRegisterSuspendResumeNotification,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{DEVICE_NOTIFY_CALLBACK, PBT_APMSUSPEND};

use super::OnSleep;

pub fn watch(on_sleep: OnSleep) {
    // Both live as long as the app: the registration is never undone.
    let hook: &'static OnSleep = Box::leak(Box::new(on_sleep));
    let params: &'static mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS =
        Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(power_changed),
            Context: std::ptr::from_ref(hook).cast_mut().cast(),
        }));
    let mut registration = std::ptr::null_mut();
    // SAFETY: with DEVICE_NOTIFY_CALLBACK the recipient is a pointer to subscribe
    // parameters, which outlive the registration.
    let error = unsafe {
        PowerRegisterSuspendResumeNotification(
            DEVICE_NOTIFY_CALLBACK,
            std::ptr::from_mut(params).cast(),
            &mut registration,
        )
    };
    if error != ERROR_SUCCESS {
        log::warn!("not publishing before sleep: registering for suspend failed ({error})");
    }
}

unsafe extern "system" fn power_changed(
    context: *const c_void,
    event: u32,
    _setting: *const c_void,
) -> u32 {
    if event == PBT_APMSUSPEND {
        // SAFETY: `context` is the leaked hook given at registration.
        let hook = unsafe { &*context.cast::<OnSleep>() };
        hook();
    }
    ERROR_SUCCESS
}
