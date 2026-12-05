//! Making downloads of cloud-only files impossible on scanning threads
//! (docs/spec/scanning.md, "First scan", step 3).
//!
//! On macOS a thread can switch off materialisation of dataless files with
//! `setiopolicy_np(IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES, IOPOL_SCOPE_THREAD,
//! IOPOL_MATERIALIZE_DATALESS_FILES_OFF)`. A `read` that would download then fails at
//! once with `EDEADLK`, which means "cloud-only, defer". Playback threads must not use
//! this: playing a cloud-only Song has to download it.
//!
//! On Windows and Linux [`forbid_downloads_on_this_thread`] does nothing yet. Windows
//! needs the Cloud Files API's equivalent, to be verified on real hardware.
//!
//! Reads the user agreed may download (**Download & read**, `scan/download.rs`, and the
//! tag editor's confirmed saves of cloud-only files) mark their thread the other way
//! with [`allow_downloads_on_this_thread`], so they download even on a thread that
//! forbade it earlier.

use std::io;
use std::marker::PhantomData;

/// While alive, this thread can't download cloud-only files. Dropping it restores the
/// thread's previous policy. It can't be sent to another thread, because the policy
/// belongs to the thread that set it.
#[derive(Debug)]
#[must_use = "downloads are allowed again as soon as the guard is dropped"]
pub struct DownloadsForbidden {
    #[cfg(target_os = "macos")]
    previous: std::ffi::c_int,
    _this_thread_only: PhantomData<*const ()>,
}

/// Forbids downloading cloud-only files on the calling thread until the returned guard
/// is dropped. Reading a cloud-only file then fails with an error for which
/// [`is_download_refused`] is true, instead of downloading it.
pub fn forbid_downloads_on_this_thread() -> io::Result<DownloadsForbidden> {
    #[cfg(target_os = "macos")]
    {
        let previous = macos::thread_policy()?;
        macos::set_thread_policy(macos::IOPOL_MATERIALIZE_DATALESS_FILES_OFF)?;
        Ok(DownloadsForbidden {
            previous,
            _this_thread_only: PhantomData,
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(DownloadsForbidden {
            _this_thread_only: PhantomData,
        })
    }
}

impl Drop for DownloadsForbidden {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if let Err(e) = macos::set_thread_policy(self.previous) {
            log::warn!("couldn't restore this thread's download policy: {e}");
        }
    }
}

/// While alive, this thread may download cloud-only files: reading one downloads it.
/// Dropping it restores the thread's previous policy. Only for reads the user asked
/// for (Download & read).
#[derive(Debug)]
#[must_use = "the thread's previous policy is back as soon as the guard is dropped"]
pub struct DownloadsAllowed {
    #[cfg(target_os = "macos")]
    previous: std::ffi::c_int,
    _this_thread_only: PhantomData<*const ()>,
}

/// Allows downloading cloud-only files on the calling thread until the returned guard
/// is dropped. That is every thread's default; this makes it so even on a thread that
/// forbade downloads, and says in the code that the reads that follow may download.
pub fn allow_downloads_on_this_thread() -> io::Result<DownloadsAllowed> {
    #[cfg(target_os = "macos")]
    {
        let previous = macos::thread_policy()?;
        macos::set_thread_policy(macos::IOPOL_MATERIALIZE_DATALESS_FILES_ON)?;
        Ok(DownloadsAllowed {
            previous,
            _this_thread_only: PhantomData,
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(DownloadsAllowed {
            _this_thread_only: PhantomData,
        })
    }
}

impl Drop for DownloadsAllowed {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if let Err(e) = macos::set_thread_policy(self.previous) {
            log::warn!("couldn't restore this thread's download policy: {e}");
        }
    }
}

/// Whether reads on this thread may download cloud-only files now.
#[cfg(test)]
pub(crate) fn downloads_allowed_here() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::thread_policy().ok() != Some(macos::IOPOL_MATERIALIZE_DATALESS_FILES_OFF)
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

/// True if `e` means "this file is cloud-only and this thread may not download it".
pub fn is_download_refused(e: &io::Error) -> bool {
    #[cfg(target_os = "macos")]
    {
        e.raw_os_error() == Some(libc::EDEADLK)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = e;
        false
    }
}

/// Runs `list` with materialisation allowed on this thread, then restores the policy.
///
/// The policy covers cloud-only folders as well as files, and a folder's listing is
/// metadata the walk needs. Only use this around directory listings, never reads.
#[cfg(target_os = "macos")]
pub(super) fn with_folder_listing_allowed<T>(
    list: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let previous = macos::thread_policy()?;
    macos::set_thread_policy(macos::IOPOL_MATERIALIZE_DATALESS_FILES_ON)?;
    let result = list();
    macos::set_thread_policy(previous)?;
    result
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_int;
    use std::io;

    // From <sys/resource.h>; not in the `libc` crate.
    const IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES: c_int = 3;
    const IOPOL_SCOPE_THREAD: c_int = 1;
    pub(super) const IOPOL_MATERIALIZE_DATALESS_FILES_OFF: c_int = 1;
    pub(super) const IOPOL_MATERIALIZE_DATALESS_FILES_ON: c_int = 2;

    // SAFETY: these match the declarations in <sys/resource.h>. They take and return
    // plain integers and touch no caller memory, so calling them is safe.
    unsafe extern "C" {
        safe fn getiopolicy_np(iotype: c_int, scope: c_int) -> c_int;
        safe fn setiopolicy_np(iotype: c_int, scope: c_int, policy: c_int) -> c_int;
    }

    pub(super) fn thread_policy() -> io::Result<c_int> {
        let policy = getiopolicy_np(
            IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES,
            IOPOL_SCOPE_THREAD,
        );
        if policy < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(policy)
        }
    }

    pub(super) fn set_thread_policy(policy: c_int) -> io::Result<()> {
        if setiopolicy_np(
            IOPOL_TYPE_VFS_MATERIALIZE_DATALESS_FILES,
            IOPOL_SCOPE_THREAD,
            policy,
        ) < 0
        {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_files_stay_readable_while_downloads_are_forbidden() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("local.mp3");
        std::fs::write(&path, b"local bytes").unwrap();

        let _guard = forbid_downloads_on_this_thread().unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), b"local bytes");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_policy_is_per_thread_and_restored_on_drop() {
        let before = macos::thread_policy().unwrap();
        {
            let _guard = forbid_downloads_on_this_thread().unwrap();
            assert_eq!(
                macos::thread_policy().unwrap(),
                macos::IOPOL_MATERIALIZE_DATALESS_FILES_OFF
            );
            let other = std::thread::spawn(|| macos::thread_policy().unwrap())
                .join()
                .unwrap();
            assert_eq!(other, before);
        }
        assert_eq!(macos::thread_policy().unwrap(), before);
    }

    #[test]
    fn downloads_are_allowed_inside_a_forbidding_thread_and_forbidden_again_after() {
        let _forbidden = forbid_downloads_on_this_thread().unwrap();
        {
            let _allowed = allow_downloads_on_this_thread().unwrap();
            assert!(downloads_allowed_here());
        }
        #[cfg(target_os = "macos")]
        assert!(!downloads_allowed_here());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn folder_listing_is_allowed_inside_and_forbidden_again_after() {
        let _guard = forbid_downloads_on_this_thread().unwrap();

        let inside = with_folder_listing_allowed(macos::thread_policy).unwrap();

        assert_eq!(inside, macos::IOPOL_MATERIALIZE_DATALESS_FILES_ON);
        assert_eq!(
            macos::thread_policy().unwrap(),
            macos::IOPOL_MATERIALIZE_DATALESS_FILES_OFF
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn edeadlk_means_download_refused() {
        assert!(is_download_refused(&io::Error::from_raw_os_error(
            libc::EDEADLK
        )));
        assert!(!is_download_refused(&io::Error::from_raw_os_error(
            libc::ENOENT
        )));
    }
}
