use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use rayon::prelude::*;

use crate::model::Node;

/// Directory traversal is limited by lock contention in the kernel's filesystem
/// layer, not by CPU. Beyond ~6 threads scans get no faster and only burn system time.
const SCAN_THREADS: usize = 6;

fn scan_pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism().map_or(SCAN_THREADS, |n| n.get().min(SCAN_THREADS));
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("scan-{i}"))
            .build()
            .expect("failed to build scan thread pool")
    })
}

/// Live counters shared between the scanning threads and the UI.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub bytes: AtomicU64,
    pub errors: AtomicU64,
    pub cancel: AtomicBool,
    pub current: Mutex<String>,
}

pub enum ScanResult {
    Done { root: Node, elapsed: Duration, errors: u64, cancelled: bool },
    Failed(String),
}

/// Scan `path` on a background thread. The result arrives on the returned channel.
pub fn spawn(path: PathBuf, progress: Arc<Progress>, ctx: eframe::egui::Context) -> mpsc::Receiver<ScanResult> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let start = Instant::now();
        let result = match fs::symlink_metadata(&path) {
            Err(e) => ScanResult::Failed(format!("Cannot read {}: {e}", path.display())),
            Ok(meta) if !meta.is_dir() => ScanResult::Failed(format!("{} is not a folder", path.display())),
            Ok(meta) => {
                let scanner = Scanner {
                    progress: progress.clone(),
                    seen_inodes: Mutex::new(HashSet::new()),
                    skip: skip_list(&path),
                };
                let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
                let root = scan_pool().install(|| scanner.scan_dir(&path, name, mtime(&meta)));
                ScanResult::Done {
                    root,
                    elapsed: start.elapsed(),
                    errors: progress.errors.load(Ordering::Relaxed),
                    cancelled: progress.cancel.load(Ordering::Relaxed),
                }
            }
        };
        let _ = tx.send(result);
        ctx.request_repaint();
    });
    rx
}

/// Pseudo filesystems and other mounted volumes that should not be counted when
/// scanning a whole disk from its root.
fn skip_list(root: &Path) -> Vec<PathBuf> {
    if root != Path::new("/") {
        return Vec::new();
    }
    ["/Volumes", "/System/Volumes", "/dev", "/proc", "/sys", "/run", "/net", "/home/.snapshots"]
        .iter()
        .map(PathBuf::from)
        .collect()
}

fn mtime(meta: &Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

struct Scanner {
    progress: Arc<Progress>,
    /// Hard-linked files are only counted once.
    seen_inodes: Mutex<HashSet<(u64, u64)>>,
    skip: Vec<PathBuf>,
}

impl Scanner {
    fn scan_dir(&self, path: &Path, name: String, modified: i64) -> Node {
        let mut node = Node::dir(name, modified);
        if self.progress.cancel.load(Ordering::Relaxed) {
            return node;
        }
        self.progress.dirs.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut current) = self.progress.current.try_lock() {
            *current = path.display().to_string();
        }

        let mut listing = Listing::default();
        if !self.list(path, &mut node, &mut listing) {
            self.progress.errors.fetch_add(1, Ordering::Relaxed);
            return node;
        }
        self.progress.files.fetch_add(listing.files, Ordering::Relaxed);
        self.progress.bytes.fetch_add(listing.bytes, Ordering::Relaxed);
        self.progress.errors.fetch_add(listing.errors, Ordering::Relaxed);

        let dirs: Vec<Node> = listing
            .subdirs
            .into_par_iter()
            .map(|(p, n, m)| self.scan_dir(&p, n, m))
            .collect();
        node.children.extend(dirs);
        node.finalize();
        node
    }

    /// Read the entries of `path`: files go into `node.children`, folders into
    /// `listing.subdirs`. Returns false if the folder cannot be opened at all.
    fn list(&self, path: &Path, node: &mut Node, listing: &mut Listing) -> bool {
        // getattrlistbulk returns names and attributes for many entries per syscall,
        // instead of one lstat per entry. Fall back if it is unavailable for this folder.
        #[cfg(target_os = "macos")]
        if bulk::list(self, path, node, listing) {
            return true;
        }
        self.list_std(path, node, listing)
    }

    fn list_std(&self, path: &Path, node: &mut Node, listing: &mut Listing) -> bool {
        let Ok(entries) = fs::read_dir(path) else { return false };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // DirEntry::metadata does not follow symlinks, so links are counted as tiny files.
            let Ok(meta) = entry.metadata() else {
                listing.errors += 1;
                continue;
            };
            if meta.is_dir() {
                self.push_dir(listing, entry.path(), name, mtime(&meta));
            } else {
                let size = self.allocated_size(&meta);
                listing.push_file(node, name, size, mtime(&meta));
            }
        }
        true
    }

    fn push_dir(&self, listing: &mut Listing, path: PathBuf, name: String, modified: i64) {
        if !self.skip.contains(&path) {
            listing.subdirs.push((path, name, modified));
        }
    }

    /// Hard-linked files are counted only the first time they are seen.
    fn dedup_hard_link(&self, nlink: u64, dev: u64, ino: u64, size: u64) -> u64 {
        if nlink > 1 && !self.seen_inodes.lock().unwrap().insert((dev, ino)) {
            return 0;
        }
        size
    }

    #[cfg(unix)]
    fn allocated_size(&self, meta: &Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        self.dedup_hard_link(meta.nlink(), meta.dev(), meta.ino(), meta.blocks() * 512)
    }

    #[cfg(not(unix))]
    fn allocated_size(&self, meta: &Metadata) -> u64 {
        let _ = &self.seen_inodes;
        meta.len()
    }
}

/// Result of reading a single folder, before recursing into its subfolders.
#[derive(Default)]
struct Listing {
    subdirs: Vec<(PathBuf, String, i64)>,
    files: u64,
    bytes: u64,
    errors: u64,
}

impl Listing {
    fn push_file(&mut self, node: &mut Node, name: String, size: u64, modified: i64) {
        self.files += 1;
        self.bytes += size;
        node.children.push(Node::file(name, size, modified));
    }
}

#[cfg(target_os = "macos")]
mod bulk {
    use std::mem::size_of;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    use super::{Listing, Node, Scanner};

    /// Not exported by the libc crate.
    const ATTR_CMN_ERROR: u32 = 0x2000_0000;
    const VDIR: u32 = 2;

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

        // Attributes are packed in the buffer in this bit order, except that RETURNED_ATTRS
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
            dirattr: 0,
            fileattr: libc::ATTR_FILE_LINKCOUNT | libc::ATTR_FILE_ALLOCSIZE,
            forkattr: 0,
        };
        let mut buf = vec![0u8; 128 * 1024];
        let mut first_call = true;
        loop {
            let count = unsafe { libc::getattrlistbulk(fd.0, (&raw mut attrs).cast(), buf.as_mut_ptr().cast(), buf.len(), 0) };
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
                    let (common, file) = (returned.commonattr, returned.fileattr);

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
                    let mut nlink = 1u32;
                    if file & libc::ATTR_FILE_LINKCOUNT != 0 {
                        nlink = read(p);
                        p = p.add(4);
                    }
                    let mut alloc = 0i64;
                    if file & libc::ATTR_FILE_ALLOCSIZE != 0 {
                        alloc = read(p);
                    }
                    entry = entry.add(len as usize);

                    if error != 0 || name.is_empty() {
                        listing.errors += 1;
                    } else if objtype == VDIR {
                        scanner.push_dir(listing, path.join(&name), name, modified);
                    } else {
                        let size = scanner.dedup_hard_link(nlink as u64, dev as u64, ino, alloc.max(0) as u64);
                        listing.push_file(node, name, size, modified);
                    }
                }
            }
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    fn scanner() -> Scanner {
        Scanner { progress: Arc::default(), seen_inodes: Mutex::default(), skip: Vec::new() }
    }

    /// Flatten a folder tree into sorted (path, size, is_dir, modified) rows using one lister.
    fn walk(s: &Scanner, path: &Path, use_bulk: bool, prefix: &str, out: &mut Vec<(String, u64, bool, i64)>) {
        let mut node = Node::dir(String::new(), 0);
        let mut listing = Listing::default();
        let ok = if use_bulk { bulk::list(s, path, &mut node, &mut listing) } else { s.list_std(path, &mut node, &mut listing) };
        assert!(ok, "cannot list {}", path.display());
        assert_eq!(listing.errors, 0);
        out.extend(node.children.iter().map(|c| (format!("{prefix}/{}", c.name), c.size, false, c.modified)));
        for (p, n, m) in &listing.subdirs {
            out.push((format!("{prefix}/{n}"), 0, true, *m));
            walk(s, p, use_bulk, &format!("{prefix}/{n}"), out);
        }
        out.sort();
    }

    #[test]
    fn bulk_listing_matches_std() {
        let root = std::env::temp_dir().join(format!("folder-size-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sub/deeper")).unwrap();
        fs::create_dir(root.join("empty")).unwrap();
        fs::write(root.join("tiny"), b"x").unwrap();
        fs::write(root.join("big"), vec![7u8; 300_000]).unwrap();
        fs::hard_link(root.join("big"), root.join("big-link")).unwrap();
        std::os::unix::fs::symlink(root.join("tiny"), root.join("link")).unwrap();
        fs::write(root.join("sub/ünïcødé ✓.txt"), vec![1u8; 5000]).unwrap();
        fs::write(root.join("sub/deeper/f"), vec![2u8; 70_000]).unwrap();

        let (mut std_rows, mut bulk_rows) = (Vec::new(), Vec::new());
        walk(&scanner(), &root, false, "", &mut std_rows);
        walk(&scanner(), &root, true, "", &mut bulk_rows);
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(bulk_rows, std_rows);
        // The hard-linked pair is counted once.
        let big: u64 = bulk_rows.iter().filter(|r| r.0.starts_with("/big")).map(|r| r.1).sum();
        assert!((300_000..600_000).contains(&big), "hard link double counted: {big}");
    }
}
