//! macOS: directory listing with `getattrlistbulk`, which returns every entry's
//! metadata in a few system calls per folder and never reads file contents.
//!
//! The only `unsafe` is the system call itself; the returned buffer is parsed with safe
//! code.

use std::ffi::OsString;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;

use super::walk::{EntryKind, FileId, Listing, RawEntry};

/// `st_flags` bit for a file whose contents are only in the cloud (`sys/stat.h`).
pub(super) const SF_DATALESS: u32 = 0x4000_0000;
/// `st_flags` bit for a file hidden in Finder.
pub(super) const UF_HIDDEN: u32 = libc::UF_HIDDEN;

/// `ATTR_CMN_ERROR` (`sys/attr.h`); not in the `libc` crate.
const ATTR_CMN_ERROR: u32 = 0x2000_0000;
/// `enum vtype` values (`sys/vnode.h`) returned as `ATTR_CMN_OBJTYPE`.
const VREG: u32 = 1;
const VDIR: u32 = 2;
const VLNK: u32 = 5;

const COMMON_ATTRS: u32 = libc::ATTR_CMN_RETURNED_ATTRS
    | libc::ATTR_CMN_NAME
    | libc::ATTR_CMN_OBJTYPE
    | libc::ATTR_CMN_MODTIME
    | libc::ATTR_CMN_FLAGS
    | libc::ATTR_CMN_FILEID
    | ATTR_CMN_ERROR;
const FILE_ATTRS: u32 = libc::ATTR_FILE_DATALENGTH;

/// True if `st_flags` (or `ATTR_CMN_FLAGS`) mark a cloud-only file.
///
/// Only `SF_DATALESS` counts. The spec's second signal (`st_blocks == 0` with a
/// non-zero size) is not used on its own, because a false positive would keep a local
/// file's Tags from ever being read, while a missed placeholder is caught by the
/// no-download policy on reading threads (`EDEADLK`).
pub(super) fn is_dataless(flags: u32) -> bool {
    flags & SF_DATALESS != 0
}

/// Lists `dir` without following symlinks or reading any file.
pub(super) fn list_dir(dir: &Path) -> io::Result<Listing> {
    let folder = std::fs::File::open(dir)?;
    let mut request = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: COMMON_ATTRS,
        volattr: 0,
        dirattr: 0,
        fileattr: FILE_ATTRS,
        forkattr: 0,
    };
    let mut buf = vec![0u8; 256 * 1024];
    let mut listing = Listing::default();
    loop {
        // SAFETY: `folder` is an open directory for the whole call, `request` is a valid
        // `attrlist`, and the kernel writes at most `buf.len()` bytes into `buf`.
        let count = unsafe {
            libc::getattrlistbulk(
                folder.as_raw_fd(),
                (&raw mut request).cast(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                0,
            )
        };
        match count {
            0 => return Ok(listing),
            n if n < 0 => {
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::Interrupted {
                    return Err(e);
                }
            }
            n => parse_entries(&buf, n.unsigned_abs() as usize, &mut listing)?,
        }
    }
}

/// Parses `count` packed entries. Attributes come in bit order, each 4-byte aligned;
/// `ATTR_CMN_RETURNED_ATTRS` says which ones are present for each entry.
fn parse_entries(buf: &[u8], count: usize, listing: &mut Listing) -> io::Result<()> {
    let bad = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "malformed getattrlistbulk entry",
        )
    };
    let mut start = 0usize;
    for _ in 0..count {
        let len = u32_at(buf, start).ok_or_else(bad)? as usize;
        let entry = buf.get(start..start + len).ok_or_else(bad)?;
        start += len;

        let mut p = 4;
        let returned_common = u32_at(entry, p).ok_or_else(bad)?;
        let returned_file = u32_at(entry, p + 12).ok_or_else(bad)?;
        p += 20; // attribute_set_t: five u32 groups

        let mut name = None;
        if returned_common & libc::ATTR_CMN_NAME != 0 {
            let offset = i32::from_ne_bytes(array_at(entry, p).ok_or_else(bad)?);
            let length = u32_at(entry, p + 4).ok_or_else(bad)? as usize;
            let begin = usize::try_from(p as i64 + i64::from(offset)).map_err(|_| bad())?;
            // The length counts the trailing NUL.
            let bytes = entry
                .get(begin..begin + length.saturating_sub(1))
                .ok_or_else(bad)?;
            name = Some(OsString::from_vec(bytes.to_vec()));
            p += 8;
        }
        let mut obj_type = 0;
        if returned_common & libc::ATTR_CMN_OBJTYPE != 0 {
            obj_type = u32_at(entry, p).ok_or_else(bad)?;
            p += 4;
        }
        let mut mtime_ms = 0;
        if returned_common & libc::ATTR_CMN_MODTIME != 0 {
            let secs = i64::from_ne_bytes(array_at(entry, p).ok_or_else(bad)?);
            let nanos = i64::from_ne_bytes(array_at(entry, p + 8).ok_or_else(bad)?);
            mtime_ms = secs.saturating_mul(1000).saturating_add(nanos / 1_000_000);
            p += 16;
        }
        let mut flags = 0;
        if returned_common & libc::ATTR_CMN_FLAGS != 0 {
            flags = u32_at(entry, p).ok_or_else(bad)?;
            p += 4;
        }
        let mut file_id = None;
        if returned_common & libc::ATTR_CMN_FILEID != 0 {
            file_id = Some(FileId::from_u64(u64::from_ne_bytes(
                array_at(entry, p).ok_or_else(bad)?,
            )));
            p += 8;
        }
        let mut error = 0;
        if returned_common & ATTR_CMN_ERROR != 0 {
            error = u32_at(entry, p).ok_or_else(bad)?;
            p += 4;
        }
        let mut size = 0;
        if returned_file & libc::ATTR_FILE_DATALENGTH != 0 {
            size = u64::from_ne_bytes(array_at(entry, p).ok_or_else(bad)?);
        }

        let Some(name) = name else {
            continue;
        };
        if error != 0 {
            let errno = i32::try_from(error).unwrap_or(libc::EIO);
            listing
                .problems
                .push((name, io::Error::from_raw_os_error(errno)));
            continue;
        }
        let kind = match obj_type {
            VREG => EntryKind::File,
            VDIR => EntryKind::Dir,
            VLNK => EntryKind::Symlink,
            _ => EntryKind::Other,
        };
        listing.entries.push(RawEntry {
            name,
            kind,
            size,
            mtime_ms,
            file_id,
            hidden: flags & UF_HIDDEN != 0,
            cloud_only: is_dataless(flags),
        });
    }
    Ok(())
}

fn array_at<const N: usize>(buf: &[u8], at: usize) -> Option<[u8; N]> {
    buf.get(at..at + N)?.try_into().ok()
}

fn u32_at(buf: &[u8], at: usize) -> Option<u32> {
    array_at(buf, at).map(u32::from_ne_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::walk::list_dir_portable;

    fn sorted(mut entries: Vec<RawEntry>) -> Vec<RawEntry> {
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        entries
    }

    #[test]
    fn bulk_listing_matches_lstat() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("a.mp3"), vec![7u8; 4321]).unwrap();
        std::fs::write(root.join("Ünïcödé name.flac"), b"").unwrap();
        std::fs::create_dir(root.join("Album")).unwrap();
        std::os::unix::fs::symlink(root.join("a.mp3"), root.join("link.mp3")).unwrap();
        std::fs::write(root.join("finder-hidden.mp3"), b"x").unwrap();
        let status = std::process::Command::new("chflags")
            .arg("hidden")
            .arg(root.join("finder-hidden.mp3"))
            .status()
            .unwrap();
        assert!(status.success());

        let bulk = list_dir(root).unwrap();
        let portable = list_dir_portable(root).unwrap();

        assert!(bulk.problems.is_empty());
        // Sizes of folders and symlinks differ between the two calls and aren't used.
        let only_file_sizes = |entries: Vec<RawEntry>| {
            let mut entries = sorted(entries);
            for e in &mut entries {
                if e.kind != EntryKind::File {
                    e.size = 0;
                }
            }
            entries
        };
        let bulk = only_file_sizes(bulk.entries);
        assert_eq!(bulk, only_file_sizes(portable.entries));
        let hidden = bulk.iter().find(|e| e.name == "finder-hidden.mp3").unwrap();
        assert!(hidden.hidden);
        assert_eq!(bulk.iter().find(|e| e.name == "a.mp3").unwrap().size, 4321);
    }

    #[test]
    fn lists_folders_larger_than_one_buffer() {
        let dir = tempfile::tempdir().unwrap();
        // ~100 bytes per entry, so 5000 entries need several 256 KiB calls.
        for i in 0..5000 {
            std::fs::write(
                dir.path()
                    .join(format!("{i:05} a fairly long song name.mp3")),
                b"",
            )
            .unwrap();
        }

        let listing = list_dir(dir.path()).unwrap();

        assert_eq!(listing.entries.len(), 5000);
    }

    #[test]
    fn dataless_flag_means_cloud_only() {
        // Measured flags (research/cloud-placeholders): local 0x40, placeholder 0x40000060.
        assert!(!is_dataless(0x40));
        assert!(is_dataless(0x4000_0060));
    }
}
