//! Windows: cloud-only detection from directory-enumeration attributes, and file IDs
//! read without recalling a file. Not yet verified against real OneDrive placeholders
//! (docs/spec/scanning.md, "Not yet verified").

use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE,
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_SYSTEM,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
    GetFileInformationByHandle,
};

use super::walk::FileId;

/// True for a file whose contents aren't on disk, so reading it would download it.
pub(super) fn is_cloud_only(attributes: u32) -> bool {
    attributes
        & (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_OFFLINE)
        != 0
}

/// True for a hidden or system file or folder (e.g. `$RECYCLE.BIN`).
pub(super) fn is_hidden(attributes: u32) -> bool {
    attributes & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0
}

/// The file's NTFS file index. The file is opened with no data access and
/// `FILE_FLAG_OPEN_NO_RECALL`, so a cloud-only file is not downloaded.
pub(super) fn file_id(path: &Path) -> io::Result<FileId> {
    let file = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` is an open handle for the whole call and `info` is a valid,
    // writable BY_HANDLE_FILE_INFORMATION.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(FileId::from_u64(
        (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recall_attributes_mean_cloud_only() {
        assert!(is_cloud_only(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS));
        assert!(is_cloud_only(FILE_ATTRIBUTE_OFFLINE));
        assert!(!is_cloud_only(0x20)); // FILE_ATTRIBUTE_ARCHIVE
    }

    #[test]
    fn file_ids_are_stable_and_distinct() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.mp3");
        let b = dir.path().join("b.mp3");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();

        assert_eq!(file_id(&a).unwrap(), file_id(&a).unwrap());
        assert_ne!(file_id(&a).unwrap(), file_id(&b).unwrap());
    }
}
