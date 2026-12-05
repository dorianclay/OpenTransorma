//! The temporary copy a write goes to, and swapping it in.
//!
//! The copy sits in the same folder as the original, so the swap is a rename within one
//! volume: atomic on macOS and Linux (`rename(2)`), and on Windows a `MoveFileExW` with
//! `MOVEFILE_REPLACE_EXISTING` (what `std::fs::rename` does). Other programs see either
//! the old file or the new one, never a half-written one.
//!
//! The copy is made with `std::fs::copy`, which also copies permissions (and, on macOS,
//! extended attributes such as Finder tags; on Windows, attributes and alternate data
//! streams), so the swapped-in file keeps them. Its modification time is the time of
//! the write. Until [`TempCopy::replace`] succeeds, dropping the copy deletes it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// A temporary copy of a file, deleted on drop unless it replaced the original.
pub(super) struct TempCopy {
    path: PathBuf,
    keep: bool,
}

impl TempCopy {
    /// Copies `original` to a new hidden file beside it.
    pub fn of(original: &Path) -> io::Result<Self> {
        let dir = original.parent().unwrap_or(Path::new("."));
        let name = format!(".opentransorma-save-{}.tmp", uuid::Uuid::new_v4().simple());
        let copy = Self {
            path: dir.join(name),
            keep: false,
        };
        // The random name never clashes with an existing file. Where the file system can
        // clone (APFS, Btrfs), the copy is a clone: quick, and no space until written.
        fs::copy(original, &copy.path)?;
        Ok(copy)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Moves the copy over `original` and makes the rename durable.
    pub fn replace(mut self, original: &Path) -> io::Result<()> {
        fs::rename(&self.path, original)?;
        self.keep = true;
        sync_dir(original);
        Ok(())
    }
}

impl Drop for TempCopy {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Flushes the folder entry of a rename (macOS and Linux; NTFS journals renames).
#[cfg(unix)]
fn sync_dir(file: &Path) {
    if let Some(dir) = file.parent() {
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        if let Ok(d) = fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
}

#[cfg(not(unix))]
fn sync_dir(_file: &Path) {}
