use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

use rayon::prelude::*;

use crate::backend::model::Node;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// Directory traversal is limited by lock contention in the kernel's filesystem
/// layer, not by CPU. Beyond ~6 threads scans get no faster and only burn system time.
const SCAN_THREADS: usize = 6;

/// On a network share each folder listing is a round trip to the server and the threads
/// mostly wait, so many more requests in flight make the scan faster (about 1.6x on a cold
/// SMB share with 32 threads instead of 6).
const NETWORK_SCAN_THREADS: usize = 32;

fn build_pool(threads: usize, name: &'static str) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(move |i| format!("{name}-{i}"))
        .build()
        .expect("failed to build scan thread pool")
}

/// `ROOMY_SCAN_THREADS` overrides the thread count of both pools, for benchmarking.
fn thread_override() -> Option<usize> {
    std::env::var("ROOMY_SCAN_THREADS").ok()?.parse().ok().filter(|&n| n > 0)
}

fn scan_pool(network: bool) -> &'static rayon::ThreadPool {
    static LOCAL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    static NETWORK: OnceLock<rayon::ThreadPool> = OnceLock::new();
    if network {
        NETWORK.get_or_init(|| build_pool(thread_override().unwrap_or(NETWORK_SCAN_THREADS), "netscan"))
    } else {
        LOCAL.get_or_init(|| {
            let threads = std::thread::available_parallelism().map_or(SCAN_THREADS, |n| n.get().min(SCAN_THREADS));
            build_pool(thread_override().unwrap_or(threads), "scan")
        })
    }
}

/// Whether `path` is on a network filesystem (SMB, NFS, AFP, WebDAV, ...).
#[cfg(target_os = "macos")]
fn is_network(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };
    let mut sfs: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut sfs) } != 0 {
        return false;
    }
    sfs.f_flags & libc::MNT_LOCAL as u32 == 0
}

/// Whether `path` is on NFS, SMB/CIFS or sshfs.
#[cfg(target_os = "linux")]
fn is_network(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    const NFS: i64 = 0x6969;
    const CIFS: i64 = 0xFF53_4D42;
    const SMB2: i64 = 0xFE53_4D42;
    const SMB: i64 = 0x517B;
    const FUSE: i64 = 0x6573_5546;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { return false };
    let mut sfs: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(c.as_ptr(), &mut sfs) } != 0 {
        return false;
    }
    // f_type is signed on some targets; compare the low 32 bits.
    match sfs.f_type as i64 & 0xFFFF_FFFF {
        NFS | CIFS | SMB2 | SMB => true,
        // FUSE does not say which filesystem it carries; /proc/mounts does.
        FUSE => is_sshfs(path),
        _ => false,
    }
}

/// Whether the mount holding `path` is sshfs, from the longest matching mount point.
#[cfg(target_os = "linux")]
fn is_sshfs(path: &Path) -> bool {
    let Ok(mounts) = fs::read_to_string("/proc/self/mounts") else { return false };
    mounts
        .lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let (_, point, kind) = (f.next()?, f.next()?, f.next()?);
            // Spaces in mount points are written as \040.
            let point = PathBuf::from(point.replace("\\040", " "));
            path.starts_with(&point).then_some((point.as_os_str().len(), kind == "fuse.sshfs"))
        })
        .max_by_key(|&(len, _)| len)
        .is_some_and(|(_, sshfs)| sshfs)
}

#[cfg(windows)]
fn is_network(path: &Path) -> bool {
    windows::is_network(path)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn is_network(_: &Path) -> bool {
    false
}

/// Live counters shared between the scanning threads and the UI.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub bytes: AtomicU64,
    pub errors: AtomicU64,
    pub cancel: AtomicBool,
}

pub enum ScanResult {
    Done { root: Node, elapsed: Duration, errors: u64, cancelled: bool },
    Failed(String),
}

/// Scan `path` on a background thread. The result arrives on the returned channel.
pub fn spawn(path: PathBuf, progress: Arc<Progress>, notify: impl Fn() + Send + 'static) -> mpsc::Receiver<ScanResult> {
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
                    #[cfg(target_os = "macos")]
                    seen_clones: IdSet::default(),
                    skip: skip_list(&path),
                    root_dev: device(&meta),
                };
                let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
                let root = scan_pool(is_network(&path)).install(|| scanner.scan_dir(&path, name, mtime(&meta)));
                ScanResult::Done {
                    root,
                    elapsed: start.elapsed(),
                    errors: progress.errors.load(Ordering::Relaxed),
                    cancelled: progress.cancel.load(Ordering::Relaxed),
                }
            }
        };
        let _ = tx.send(result);
        notify();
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

#[cfg(unix)]
fn device(meta: &Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.dev()
}

#[cfg(not(unix))]
fn device(_: &Metadata) -> u64 {
    0
}

/// A folder on another device, or flagged as a mount point, is another filesystem
/// (network share, disk image, other volume) and is not descended into.
fn is_boundary(root_dev: u64, dev: u64, mount_point: bool) -> bool {
    mount_point || dev != root_dev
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
    /// Clone ids of the files counted so far. A scan stays on one device, so the id alone
    /// identifies the family.
    #[cfg(target_os = "macos")]
    seen_clones: IdSet,
    skip: Vec<PathBuf>,
    /// Device of the scan root; folders on other devices are not entered.
    root_dev: u64,
}

impl Scanner {
    fn scan_dir(&self, path: &Path, name: String, modified: i64) -> Node {
        let mut node = Node::dir(name, modified);
        if self.progress.cancel.load(Ordering::Relaxed) {
            return node;
        }
        self.progress.dirs.fetch_add(1, Ordering::Relaxed);

        let mut listing = Listing::default();
        if !self.list(path, &mut listing) {
            self.progress.errors.fetch_add(1, Ordering::Relaxed);
            return node;
        }
        self.progress.files.fetch_add(listing.files, Ordering::Relaxed);
        self.progress.bytes.fetch_add(listing.bytes, Ordering::Relaxed);
        self.progress.errors.fetch_add(listing.errors, Ordering::Relaxed);

        let mut children = listing.children;
        children.par_extend(listing.subdirs.into_par_iter().map(|(p, n, m)| self.scan_dir(&p, n, m)));
        // Boxing drops the spare capacity, which would otherwise stay for the life of the tree.
        node.children = children.into_boxed_slice();
        node.finalize();
        node
    }

    /// Read the entries of `path`: files go into `listing.children`, folders into
    /// `listing.subdirs`. Returns false if the folder cannot be opened at all.
    fn list(&self, path: &Path, listing: &mut Listing) -> bool {
        // getattrlistbulk returns names and attributes for many entries per syscall,
        // instead of one lstat per entry. Fall back if it is unavailable for this folder.
        #[cfg(target_os = "macos")]
        if macos::list(self, path, listing) {
            return true;
        }
        self.list_std(path, listing)
    }

    fn list_std(&self, path: &Path, listing: &mut Listing) -> bool {
        let Ok(entries) = fs::read_dir(path) else { return false };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // DirEntry::metadata does not follow symlinks, so links are counted as tiny files.
            let Ok(meta) = entry.metadata() else {
                listing.errors += 1;
                continue;
            };
            if meta.is_dir() {
                self.push_dir(listing, entry.path(), name, mtime(&meta), device(&meta), false);
            } else {
                let size = self.allocated_size(&entry.path(), &meta);
                listing.push_file(name, size, mtime(&meta));
            }
        }
        true
    }

    /// Queue a folder for scanning. A folder on another filesystem is kept as an
    /// empty node so it still shows up, but is not entered.
    #[allow(clippy::too_many_arguments)]
    fn push_dir(&self, listing: &mut Listing, path: PathBuf, name: String, modified: i64, dev: u64, mount_point: bool) {
        if self.skip.contains(&path) {
            return;
        }
        if is_boundary(self.root_dev, dev, mount_point) {
            listing.children.push(Node::dir(name, modified));
        } else {
            listing.subdirs.push((path, name, modified));
        }
    }

    /// Hard-linked files are counted only the first time they are seen.
    #[cfg(any(unix, windows))]
    fn dedup_hard_link(&self, nlink: u64, dev: u64, ino: u64, size: u64) -> u64 {
        if nlink > 1 && !self.seen_inodes.lock().unwrap().insert((dev, ino)) {
            return 0;
        }
        size
    }

    #[cfg(unix)]
    fn allocated_size(&self, _path: &Path, meta: &Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        self.dedup_hard_link(meta.nlink(), meta.dev(), meta.ino(), meta.blocks() * 512)
    }

    /// The link count is not in the folder listing, so every file with data is opened
    /// once to read it.
    #[cfg(windows)]
    fn allocated_size(&self, path: &Path, meta: &Metadata) -> u64 {
        let size = windows::size_on_disk(path, meta);
        if size == 0 {
            return 0;
        }
        match windows::link_identity(path) {
            Some((links, volume, index)) => self.dedup_hard_link(links, volume, index, size),
            None => size,
        }
    }

    #[cfg(not(any(unix, windows)))]
    fn allocated_size(&self, _path: &Path, meta: &Metadata) -> u64 {
        let _ = &self.seen_inodes;
        meta.len()
    }
}

/// A concurrent set of ids, split into shards so the scan threads rarely wait on each other.
/// Every file with data on APFS goes through it, so it uses a cheap hash instead of SipHash.
#[cfg(target_os = "macos")]
struct IdSet {
    shards: [Mutex<HashSet<u64, std::hash::BuildHasherDefault<IdHasher>>>; 64],
}

#[cfg(target_os = "macos")]
impl Default for IdSet {
    fn default() -> Self {
        Self { shards: std::array::from_fn(|_| Mutex::default()) }
    }
}

#[cfg(target_os = "macos")]
impl IdSet {
    /// Returns false if `id` was already in the set.
    fn insert(&self, id: u64) -> bool {
        // The top bits of the product pick the shard; hashbrown uses the top 7 and the low bits.
        let shard = (id.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 51) as usize % self.shards.len();
        self.shards[shard].lock().unwrap().insert(id)
    }
}

#[cfg(target_os = "macos")]
#[derive(Default)]
struct IdHasher(u64);

#[cfg(target_os = "macos")]
impl std::hash::Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, _: &[u8]) {
        unreachable!("only u64 ids are hashed");
    }

    fn write_u64(&mut self, id: u64) {
        self.0 = id.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

/// Result of reading a single folder, before recursing into its subfolders.
#[derive(Default)]
struct Listing {
    /// Files, and folders that are not entered.
    children: Vec<Node>,
    subdirs: Vec<(PathBuf, String, i64)>,
    files: u64,
    bytes: u64,
    errors: u64,
}

impl Listing {
    fn push_file(&mut self, name: String, size: u64, modified: i64) {
        self.files += 1;
        self.bytes += size;
        self.children.push(Node::file(name, size, modified));
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    fn scanner(root: &Path) -> Scanner {
        let root_dev = device(&fs::symlink_metadata(root).unwrap());
        Scanner { progress: Arc::default(), seen_inodes: Mutex::default(), seen_clones: IdSet::default(), skip: Vec::new(), root_dev }
    }

    #[test]
    fn boundary_decision() {
        assert!(!is_boundary(5, 5, false));
        assert!(is_boundary(5, 6, false));
        assert!(is_boundary(5, 5, true));
        assert!(is_boundary(5, 6, true));
    }

    /// Detaches the disk image on every exit path.
    struct Mounted(PathBuf);

    impl Drop for Mounted {
        fn drop(&mut self) {
            let _ = std::process::Command::new("hdiutil").arg("detach").arg("-force").arg(&self.0).output();
        }
    }

    #[test]
    fn scan_does_not_enter_mounted_volume() {
        use std::process::Command;
        let tmp = std::env::temp_dir().join(format!("roomy-mnt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let mnt = tmp.join("scanroot/mnt");
        fs::create_dir_all(&mnt).unwrap();
        fs::write(tmp.join("scanroot/outside"), vec![1u8; 10_000]).unwrap();
        let img = tmp.join("img.dmg");
        let created = Command::new("hdiutil").args(["create", "-size", "2m", "-fs", "HFS+", "-volname", "T"]).arg(&img).output();
        if !created.is_ok_and(|o| o.status.success()) {
            eprintln!("skipping: hdiutil create failed");
            let _ = fs::remove_dir_all(&tmp);
            return;
        }
        let attached = Command::new("hdiutil").args(["attach", "-nobrowse", "-mountpoint"]).arg(&mnt).arg(&img).output();
        if !attached.is_ok_and(|o| o.status.success()) {
            eprintln!("skipping: hdiutil attach failed");
            let _ = fs::remove_dir_all(&tmp);
            return;
        }
        let guard = Mounted(mnt.clone());
        fs::write(mnt.join("inside"), vec![2u8; 200_000]).unwrap();

        let root = tmp.join("scanroot");
        let s = scanner(&root);
        // Record what the bulk call reports for the mount point.
        let mut listing = Listing::default();
        assert!(macos::list(&s, &root, &mut listing));
        assert!(listing.subdirs.is_empty(), "mount point was queued for scanning");
        assert!(listing.children.iter().any(|c| &*c.name == "mnt" && c.is_dir && c.children.is_empty()));

        let progress: Arc<Progress> = Arc::default();
        let rx = spawn(root.clone(), progress, || {});
        let ScanResult::Done { root: tree, .. } = rx.recv().unwrap() else { panic!("scan failed") };
        let mnt_node = tree.children.iter().find(|c| &*c.name == "mnt").expect("mount point still listed");
        assert!(mnt_node.is_dir && mnt_node.children.is_empty() && mnt_node.size == 0);
        assert!(tree.size < 100_000, "image contents were counted: {}", tree.size);

        drop(guard);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn apfs_clones_are_counted_once() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let root = std::env::temp_dir().join(format!("roomy-clone-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sub")).unwrap();
        const SIZE: u64 = 2_000_000;
        fs::write(root.join("orig"), vec![9u8; SIZE as usize]).unwrap();
        let c = |p: &Path| CString::new(p.as_os_str().as_bytes()).unwrap();
        for copy in ["copy1", "sub/copy2"] {
            if unsafe { libc::clonefile(c(&root.join("orig")).as_ptr(), c(&root.join(copy)).as_ptr(), 0) } != 0 {
                eprintln!("skipping: temp dir does not support clones");
                let _ = fs::remove_dir_all(&root);
                return;
            }
        }
        // An ordinary file with the same contents still counts in full.
        fs::write(root.join("separate"),vec![9u8; SIZE as usize]).unwrap();
        let rx = spawn(root.clone(), Arc::default(), || {});
        let ScanResult::Done { root: tree, .. } = rx.recv().unwrap() else { panic!("scan failed") };
        fs::remove_dir_all(&root).unwrap();
        // orig + its two clones take SIZE on disk, plus SIZE for the separate file.
        assert!((2 * SIZE..2 * SIZE + 100_000).contains(&tree.size), "clones double counted: {}", tree.size);
    }

    /// Scan `root` and return the tree and the error count.
    fn scan_tree(root: &Path) -> (Node, u64) {
        let rx = spawn(root.to_path_buf(), Arc::default(), || {});
        let ScanResult::Done { root: tree, errors, .. } = rx.recv().unwrap() else { panic!("scan failed") };
        (tree, errors)
    }

    /// Follow `names` down from `tree`, returning the node at the end.
    fn descend<'a>(tree: &'a Node, names: impl IntoIterator<Item = &'a str>) -> Option<&'a Node> {
        names.into_iter().try_fold(tree, |node, name| node.children.iter().find(|c| &*c.name == name))
    }

    #[test]
    fn scans_folders_nested_deep() {
        let root = std::env::temp_dir().join(format!("roomy-deep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        // 200 levels of short names: well under the 1024-byte path limit.
        let names: Vec<String> = (0..200).map(|i| (i % 10).to_string()).collect();
        let deep = names.iter().fold(root.clone(), |p, n| p.join(n));
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("bottom.bin"), vec![3u8; 50_000]).unwrap();

        let (tree, errors) = scan_tree(&root);
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(errors, 0);
        let file = descend(&tree, names.iter().map(String::as_str).chain(["bottom.bin"])).expect("deep file in the tree");
        assert!(!file.is_dir && file.size >= 50_000);
        assert_eq!(tree.files, 1);
    }

    #[test]
    fn scans_folders_past_the_path_length_limit() {
        // Paths longer than PATH_MAX (1024 bytes) cannot be opened by full path.
        let root = std::env::temp_dir().join(format!("roomy-long-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let segment = "a-fairly-long-folder-name-xx"; // 28 bytes
        assert_eq!(segment.len(), 28);
        // create_dir_all would hit the same limit; build it one level at a time from inside.
        let cwd = std::env::current_dir().unwrap();
        std::env::set_current_dir(&root).unwrap();
        for _ in 0..60 {
            fs::create_dir(segment).unwrap();
            std::env::set_current_dir(segment).unwrap();
        }
        fs::write("bottom.bin", vec![4u8; 50_000]).unwrap();
        std::env::set_current_dir(cwd).unwrap();
        assert!((0..60).fold(root.clone(), |p, _| p.join(segment)).as_os_str().len() > 1024);

        let (tree, errors) = scan_tree(&root);
        // rm -rf copes with long paths; remove_dir_all may not.
        std::process::Command::new("rm").arg("-rf").arg(&root).status().unwrap();
        assert_eq!(errors, 0, "folders past the limit were unreadable");
        let file = descend(&tree, std::iter::repeat_n(segment, 60).chain(["bottom.bin"])).expect("long-path file in the tree");
        assert!(!file.is_dir && file.size >= 50_000);
    }

    /// Flatten a folder tree into sorted (path, size, is_dir, modified) rows using one lister.
    fn walk(s: &Scanner, path: &Path, use_bulk: bool, prefix: &str, out: &mut Vec<(String, u64, bool, i64)>) {
        let mut listing = Listing::default();
        let ok = if use_bulk { macos::list(s, path, &mut listing) } else { s.list_std(path, &mut listing) };
        assert!(ok, "cannot list {}", path.display());
        assert_eq!(listing.errors, 0);
        out.extend(listing.children.iter().map(|c| (format!("{prefix}/{}", c.name), c.size, false, c.modified)));
        for (p, n, m) in &listing.subdirs {
            out.push((format!("{prefix}/{n}"), 0, true, *m));
            walk(s, p, use_bulk, &format!("{prefix}/{n}"), out);
        }
        out.sort();
    }

    #[test]
    fn bulk_listing_matches_std() {
        let root = std::env::temp_dir().join(format!("roomy-test-{}", std::process::id()));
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
        walk(&scanner(&root), &root, false, "", &mut std_rows);
        walk(&scanner(&root), &root, true, "", &mut bulk_rows);
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(bulk_rows, std_rows);
        // The hard-linked pair is counted once.
        let big: u64 = bulk_rows.iter().filter(|r| r.0.starts_with("/big")).map(|r| r.1).sum();
        assert!((300_000..600_000).contains(&big), "hard link double counted: {big}");
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn hard_links_are_counted_once() {
        let root = std::env::temp_dir().join(format!("roomy-hl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("big"), vec![7u8; 300_000]).unwrap();
        fs::hard_link(root.join("big"), root.join("sub/big-link")).unwrap();
        fs::write(root.join("other"), vec![1u8; 50_000]).unwrap();
        let rx = spawn(root.clone(), Arc::default(), || {});
        let ScanResult::Done { root: tree, .. } = rx.recv().unwrap() else { panic!("scan failed") };
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(tree.size, 350_000);
    }
}

#[cfg(all(test, target_os = "macos"))]
mod bench;
