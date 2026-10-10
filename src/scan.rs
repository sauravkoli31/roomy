use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use rayon::prelude::*;

use crate::model::Node;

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
                let root = scanner.scan_dir(&path, name, mtime(&meta));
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

        let entries = match fs::read_dir(path) {
            Ok(entries) => entries,
            Err(_) => {
                self.progress.errors.fetch_add(1, Ordering::Relaxed);
                return node;
            }
        };

        let mut subdirs = Vec::new();
        let (mut files, mut bytes) = (0u64, 0u64);
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // DirEntry::metadata does not follow symlinks, so links are counted as tiny files.
            let Ok(meta) = entry.metadata() else {
                self.progress.errors.fetch_add(1, Ordering::Relaxed);
                continue;
            };
            if meta.is_dir() {
                let child_path = entry.path();
                if !self.skip.contains(&child_path) {
                    subdirs.push((child_path, name, mtime(&meta)));
                }
            } else {
                let size = self.allocated_size(&meta);
                files += 1;
                bytes += size;
                node.children.push(Node::file(name, size, mtime(&meta)));
            }
        }
        self.progress.files.fetch_add(files, Ordering::Relaxed);
        self.progress.bytes.fetch_add(bytes, Ordering::Relaxed);

        let dirs: Vec<Node> = subdirs
            .into_par_iter()
            .map(|(p, n, m)| self.scan_dir(&p, n, m))
            .collect();
        node.children.extend(dirs);
        node.finalize();
        node
    }

    #[cfg(unix)]
    fn allocated_size(&self, meta: &Metadata) -> u64 {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() > 1 && !self.seen_inodes.lock().unwrap().insert((meta.dev(), meta.ino())) {
            return 0;
        }
        meta.blocks() * 512
    }

    #[cfg(not(unix))]
    fn allocated_size(&self, meta: &Metadata) -> u64 {
        let _ = &self.seen_inodes;
        meta.len()
    }
}
