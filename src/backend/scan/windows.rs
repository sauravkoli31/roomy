//! Size on disk and hard-link identity on Windows, where std exposes neither.

use std::ffi::c_void;
use std::fs::Metadata;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::Path;

const FILE_ATTRIBUTE_SPARSE_FILE: u32 = 0x200;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_ATTRIBUTE_COMPRESSED: u32 = 0x800;
const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x4_0000;
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
/// Files whose space on disk can be smaller than their length: sparse and compressed
/// files, and cloud placeholders (OneDrive "online-only"), which are reparse points.
const SMALLER_ON_DISK: u32 = FILE_ATTRIBUTE_SPARSE_FILE
    | FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_COMPRESSED
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

const INVALID_FILE_SIZE: u32 = u32::MAX;
const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;
const FILE_SHARE_ALL: u32 = 0x7;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

/// BY_HANDLE_FILE_INFORMATION from <fileapi.h>; FILETIME is two DWORDs.
#[repr(C)]
#[derive(Default)]
struct ByHandleFileInformation {
    attributes: u32,
    creation_time: [u32; 2],
    last_access_time: [u32; 2],
    last_write_time: [u32; 2],
    volume_serial_number: u32,
    file_size_high: u32,
    file_size_low: u32,
    number_of_links: u32,
    file_index_high: u32,
    file_index_low: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCompressedFileSizeW(file_name: *const u16, file_size_high: *mut u32) -> u32;
    fn CreateFileW(
        file_name: *const u16,
        desired_access: u32,
        share_mode: u32,
        security_attributes: *const c_void,
        creation_disposition: u32,
        flags_and_attributes: u32,
        template_file: *mut c_void,
    ) -> *mut c_void;
    fn GetFileInformationByHandle(file: *mut c_void, information: *mut ByHandleFileInformation) -> i32;
    fn CloseHandle(object: *mut c_void) -> i32;
    fn GetLastError() -> u32;
    fn GetDriveTypeW(root_path_name: *const u16) -> u32;
}

const DRIVE_REMOTE: u32 = 4;

/// Whether `path` is on a network share: a UNC path (`\\server\share`) or a mapped drive.
pub(super) fn is_network(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(prefix)) = path.components().next() else { return false };
    let letter = match prefix.kind() {
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => return true,
        Prefix::Disk(l) | Prefix::VerbatimDisk(l) => l,
        _ => return false,
    };
    let root: Vec<u16> = [letter, b':', b'\\', 0].iter().map(|&b| b as u16).collect();
    unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
}

/// NUL-terminated UTF-16 path. Absolute paths get the `\\?\` prefix, which lifts the
/// 260 character limit of the wide-character file functions.
fn wide(path: &Path) -> Vec<u16> {
    const SEP: u16 = b'\\' as u16;
    let mut raw: Vec<u16> = path.as_os_str().encode_wide().map(|c| if c == b'/' as u16 { SEP } else { c }).collect();
    let verbatim = raw.starts_with(&[SEP, SEP, b'?' as u16, SEP]);
    let unc = !verbatim && raw.starts_with(&[SEP, SEP]);
    let drive = raw.len() >= 3 && raw[1] == b':' as u16 && raw[2] == SEP;
    let mut out: Vec<u16> = Vec::with_capacity(raw.len() + 9);
    if unc {
        out.extend(r"\\?\UNC".encode_utf16());
        raw.remove(0); // "\\server\share" → "\server\share"
    } else if drive {
        out.extend(r"\\?\".encode_utf16());
    }
    out.extend(raw);
    out.push(0);
    out
}

/// Bytes the file takes on disk. Ordinary files are taken at their length, which the
/// folder listing already provides; only files that can be smaller on disk cost a call.
pub(super) fn size_on_disk(path: &Path, meta: &Metadata) -> u64 {
    if meta.file_attributes() & SMALLER_ON_DISK == 0 {
        return meta.len();
    }
    let name = wide(path);
    let mut high = 0u32;
    // SAFETY: `name` is NUL-terminated and `high` outlives the call.
    let low = unsafe { GetCompressedFileSizeW(name.as_ptr(), &mut high) };
    if low == INVALID_FILE_SIZE && unsafe { GetLastError() } != 0 {
        return meta.len();
    }
    (u64::from(high) << 32) | u64::from(low)
}

/// (link count, volume serial number, file index) of the file itself, not of a link
/// target. `None` when the file cannot be opened; it is then counted as not linked.
pub(super) fn link_identity(path: &Path) -> Option<(u64, u64, u64)> {
    let name = wide(path);
    // Zero access rights are enough to read attributes, and do not recall cloud files.
    // SAFETY: `name` is NUL-terminated; the handle is closed below.
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            0,
            FILE_SHARE_ALL,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut info = ByHandleFileInformation::default();
    // SAFETY: `handle` is open and `info` has the layout the call fills in.
    let ok = unsafe { GetFileInformationByHandle(handle, &mut info) } != 0;
    unsafe { CloseHandle(handle) };
    ok.then(|| {
        let index = (u64::from(info.file_index_high) << 32) | u64::from(info.file_index_low);
        (u64::from(info.number_of_links), u64::from(info.volume_serial_number), index)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(path: &str) -> String {
        let w = wide(Path::new(path));
        assert_eq!(w.last(), Some(&0));
        String::from_utf16(&w[..w.len() - 1]).unwrap()
    }

    #[test]
    fn wide_paths_are_verbatim() {
        assert_eq!(text(r"C:\Users\a.txt"), r"\\?\C:\Users\a.txt");
        assert_eq!(text("C:/Users/a.txt"), r"\\?\C:\Users\a.txt");
        assert_eq!(text(r"\\nas\share\a.txt"), r"\\?\UNC\nas\share\a.txt");
        assert_eq!(text(r"\\?\C:\a.txt"), r"\\?\C:\a.txt");
        assert_eq!(text(r"relative\a.txt"), r"relative\a.txt");
    }

    #[test]
    fn hard_links_share_an_identity() {
        let dir = std::env::temp_dir().join(format!("roomy-win-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a"), vec![7u8; 300_000]).unwrap();
        std::fs::hard_link(dir.join("a"), dir.join("b")).unwrap();
        std::fs::write(dir.join("c"), b"x").unwrap();
        let (a, b, c) = (link_identity(&dir.join("a")).unwrap(), link_identity(&dir.join("b")).unwrap(), link_identity(&dir.join("c")).unwrap());
        let meta = std::fs::symlink_metadata(dir.join("a")).unwrap();
        let size = size_on_disk(&dir.join("a"), &meta);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.0, 2);
        assert_eq!(c.0, 1);
        assert_ne!(a.2, c.2);
        assert_eq!(size, 300_000);
    }
}
