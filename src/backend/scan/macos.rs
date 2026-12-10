use std::cell::RefCell;
use std::mem::size_of;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::{Listing, Scanner};

/// Not exported by the libc crate.
const ATTR_CMN_ERROR: u32 = 0x2000_0000;
const VDIR: u32 = 2;

thread_local! {
    /// One listing buffer per scan thread, instead of a fresh 128 KB allocation per folder.
    static BUF: RefCell<Vec<u8>> = RefCell::new(vec![0u8; 128 * 1024]);
}

/// Closes the directory descriptor on every return path.
struct Fd(libc::c_int);

impl Drop for Fd {
    fn drop(&mut self) {
        unsafe { libc::close(self.0) };
    }
}

/// Open the folder at `path` by walking down from "/" one component at a time, for paths
/// (or from the current folder, for a relative path)
/// longer than PATH_MAX (1024 bytes) that `open` rejects with ENAMETOOLONG. Each step is
/// relative to the previous folder, so no single call sees the full path. Symlinks are
/// followed on the way: the scan root can sit under one (/var, /tmp), and the scanner
/// never queues a symlink as a folder. Returns the folder's descriptor, or -1.
fn open_long(path: &Path) -> libc::c_int {
    use std::path::Component;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
    let start = if path.is_absolute() { c"/" } else { c"." };
    let mut dir = Fd(unsafe { libc::open(start.as_ptr(), flags) });
    if dir.0 < 0 {
        return -1;
    }
    for part in path.components() {
        let Component::Normal(name) = part else { continue };
        let mut cname = name.as_bytes().to_vec();
        cname.push(0);
        let next = unsafe { libc::openat(dir.0, cname.as_ptr().cast(), flags) };
        if next < 0 {
            return -1;
        }
        // Replacing `dir` closes the parent.
        dir = Fd(next);
    }
    let fd = dir.0;
    std::mem::forget(dir);
    fd
}

unsafe fn read<T: Copy>(p: *const u8) -> T {
    std::ptr::read_unaligned(p as *const T)
}

/// List `path` with getattrlistbulk(2). Returns false, having added nothing, when the
/// folder cannot be opened or the call is not supported, so the caller can fall back.
pub(super) fn list(scanner: &Scanner, path: &Path, listing: &mut Listing) -> bool {
    let mut cpath = Vec::with_capacity(path.as_os_str().len() + 1);
    cpath.extend_from_slice(path.as_os_str().as_bytes());
    cpath.push(0);
    let mut fd = unsafe { libc::open(cpath.as_ptr().cast(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC) };
    if fd < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ENAMETOOLONG) {
        fd = open_long(path);
    }
    if fd < 0 {
        return false;
    }
    let fd = Fd(fd);
    BUF.with_borrow_mut(|buf| read_entries(scanner, path, &fd, buf, listing))
}

fn read_entries(scanner: &Scanner, path: &Path, fd: &Fd, buf: &mut [u8], listing: &mut Listing) -> bool {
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
        // With FSOPT_ATTR_CMN_EXTENDED, forkattr holds extended common attributes. The clone id
        // costs nothing extra; the clone count and private size roughly double the time of the
        // call, so they are not asked for here (see `private_size`).
        forkattr: libc::ATTR_CMNEXT_CLONEID,
    };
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
        listing.children.reserve(count as usize);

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
                let mut cname: *const libc::c_char = std::ptr::null();
                if common & libc::ATTR_CMN_NAME != 0 {
                    let r: libc::attrreference_t = read(p);
                    let start = p.offset(r.attr_dataoffset as isize);
                    // NUL-terminated in the buffer; `attr_length` includes the terminator.
                    cname = start.cast();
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
                // Only APFS returns this; elsewhere the file counts in full.
                let mut clone_id = None;
                if ext & libc::ATTR_CMNEXT_CLONEID != 0 {
                    clone_id = Some(read::<u64>(p));
                }
                entry = entry.add(len as usize);

                if error != 0 || name.is_empty() {
                    listing.errors += 1;
                } else if objtype == VDIR {
                    scanner.push_dir(listing, path.join(&name), name, modified, dev as u64, mount_point);
                } else {
                    let mut size = scanner.dedup_hard_link(nlink as u64, dev as u64, ino, alloc.max(0) as u64);
                    if let Some(id) = clone_id.filter(|_| size > 0) {
                        if !scanner.seen_clones.insert(id) {
                            size = private_size(fd.0, cname).map_or(size, |private| private.min(size));
                        }
                    }
                    listing.push_file(name, size, modified);
                }
            }
        }
    }
}

/// The bytes only this file owns, by name within the open folder `dir`. APFS takes long to
/// work this out, so it is asked only for files whose clone id was already seen in this scan.
unsafe fn private_size(dir: libc::c_int, name: *const libc::c_char) -> Option<u64> {
    #[repr(C, packed(4))]
    struct Reply {
        len: u32,
        returned: libc::attribute_set_t,
        private: i64,
    }
    let mut attrs = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS,
        volattr: 0,
        dirattr: 0,
        fileattr: 0,
        forkattr: libc::ATTR_CMNEXT_PRIVATESIZE,
    };
    let mut reply: Reply = std::mem::zeroed();
    let options = (libc::FSOPT_NOFOLLOW | libc::FSOPT_ATTR_CMN_EXTENDED) as libc::c_ulong;
    let rc = libc::getattrlistat(dir, name, (&raw mut attrs).cast(), (&raw mut reply).cast(), size_of::<Reply>(), options);
    let (returned, private) = (reply.returned, reply.private);
    (rc == 0 && returned.forkattr & libc::ATTR_CMNEXT_PRIVATESIZE != 0).then_some(private.max(0) as u64)
}
