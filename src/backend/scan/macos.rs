use std::mem::size_of;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::{Listing, Node, Scanner};

/// Not exported by the libc crate.
const ATTR_CMN_ERROR: u32 = 0x2000_0000;
const VDIR: u32 = 2;
/// Number of files sharing this file's clone family; not exported by the libc crate.
const ATTR_CMNEXT_CLONE_REFCNT: u32 = 0x0000_1000;

/// Closes the directory descriptor on every return path.
struct Fd(libc::c_int);

impl Drop for Fd {
    fn drop(&mut self) {
        unsafe { libc::close(self.0) };
    }
}

unsafe fn read<T: Copy>(p: *const u8) -> T {
    std::ptr::read_unaligned(p as *const T)
}

/// List `path` with getattrlistbulk(2). Returns false, having added nothing, when the
/// folder cannot be opened or the call is not supported, so the caller can fall back.
pub(super) fn list(scanner: &Scanner, path: &Path, node: &mut Node, listing: &mut Listing) -> bool {
    let mut cpath = Vec::with_capacity(path.as_os_str().len() + 1);
    cpath.extend_from_slice(path.as_os_str().as_bytes());
    cpath.push(0);
    let fd = unsafe { libc::open(cpath.as_ptr().cast(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
    if fd < 0 {
        return false;
    }
    let fd = Fd(fd);

    // Attributes are packed in the buffer in this bit order (common, then directory,
    // then file attributes), except that RETURNED_ATTRS
    // always comes first and ERROR directly after it.
    let mut attrs = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS
            | libc::ATTR_CMN_NAME
            | libc::ATTR_CMN_DEVID
            | libc::ATTR_CMN_OBJTYPE
            | libc::ATTR_CMN_MODTIME
            | libc::ATTR_CMN_FILEID
            | ATTR_CMN_ERROR,
        volattr: 0,
        dirattr: libc::ATTR_DIR_MOUNTSTATUS,
        fileattr: libc::ATTR_FILE_LINKCOUNT | libc::ATTR_FILE_ALLOCSIZE,
        // With FSOPT_ATTR_CMN_EXTENDED, forkattr holds extended common attributes.
        forkattr: libc::ATTR_CMNEXT_PRIVATESIZE | libc::ATTR_CMNEXT_CLONEID | ATTR_CMNEXT_CLONE_REFCNT,
    };
    let mut buf = vec![0u8; 128 * 1024];
    let mut first_call = true;
    loop {
        let count = unsafe { libc::getattrlistbulk(fd.0, (&raw mut attrs).cast(), buf.as_mut_ptr().cast(), buf.len(), libc::FSOPT_ATTR_CMN_EXTENDED as u64) };
        if count < 0 {
            if first_call {
                return false;
            }
            listing.errors += 1;
            return true;
        }
        if count == 0 {
            return true;
        }
        first_call = false;
        node.children.reserve(count as usize);

        let mut entry = buf.as_ptr();
        for _ in 0..count {
            // SAFETY: the kernel wrote `count` packed records into `buf`, each starting
            // with its own length and containing exactly the attributes it reports.
            unsafe {
                let len: u32 = read(entry);
                let mut p = entry.add(4);
                let returned: libc::attribute_set_t = read(p);
                p = p.add(size_of::<libc::attribute_set_t>());
                let (common, dir, file, ext) = (returned.commonattr, returned.dirattr, returned.fileattr, returned.forkattr);

                let mut error = 0u32;
                if common & ATTR_CMN_ERROR != 0 {
                    error = read(p);
                    p = p.add(4);
                }
                let mut name = String::new();
                if common & libc::ATTR_CMN_NAME != 0 {
                    let r: libc::attrreference_t = read(p);
                    let start = p.offset(r.attr_dataoffset as isize);
                    let bytes = std::slice::from_raw_parts(start, (r.attr_length as usize).saturating_sub(1));
                    name = String::from_utf8_lossy(bytes).into_owned();
                    p = p.add(size_of::<libc::attrreference_t>());
                }
                let mut dev = 0i32;
                if common & libc::ATTR_CMN_DEVID != 0 {
                    dev = read(p);
                    p = p.add(4);
                }
                let mut objtype = 0u32;
                if common & libc::ATTR_CMN_OBJTYPE != 0 {
                    objtype = read(p);
                    p = p.add(4);
                }
                let mut modified = 0i64;
                if common & libc::ATTR_CMN_MODTIME != 0 {
                    modified = read::<libc::timespec>(p).tv_sec;
                    p = p.add(size_of::<libc::timespec>());
                }
                let mut ino = 0u64;
                if common & libc::ATTR_CMN_FILEID != 0 {
                    ino = read(p);
                    p = p.add(8);
                }
                let mut mount_point = false;
                if dir & libc::ATTR_DIR_MOUNTSTATUS != 0 {
                    mount_point = read::<u32>(p) & libc::DIR_MNTSTATUS_MNTPOINT != 0;
                    p = p.add(4);
                }
                let mut nlink = 1u32;
                if file & libc::ATTR_FILE_LINKCOUNT != 0 {
                    nlink = read(p);
                    p = p.add(4);
                }
                let mut alloc = 0i64;
                if file & libc::ATTR_FILE_ALLOCSIZE != 0 {
                    alloc = read(p);
                    p = p.add(8);
                }
                // Only APFS returns these; elsewhere the file counts in full.
                let mut private = 0i64;
                if ext & libc::ATTR_CMNEXT_PRIVATESIZE != 0 {
                    private = read(p);
                    p = p.add(8);
                }
                let mut clone_id = 0u64;
                if ext & libc::ATTR_CMNEXT_CLONEID != 0 {
                    clone_id = read(p);
                    p = p.add(8);
                }
                let mut clone_refcount = 0u32;
                if ext & ATTR_CMNEXT_CLONE_REFCNT != 0 {
                    clone_refcount = read(p);
                }
                entry = entry.add(len as usize);

                if error != 0 || name.is_empty() {
                    listing.errors += 1;
                } else if objtype == VDIR {
                    scanner.push_dir(node, listing, path.join(&name), name, modified, dev as u64, mount_point);
                } else {
                    let mut size = scanner.dedup_hard_link(nlink as u64, dev as u64, ino, alloc.max(0) as u64);
                    if size > 0 {
                        size = scanner.dedup_clone(clone_refcount, dev as u64, clone_id, size, private.max(0) as u64);
                    }
                    listing.push_file(node, name, size, modified);
                }
            }
        }
    }
}
