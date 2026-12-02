//! Move files and folders to the system Trash / Recycle Bin on a background thread. Nothing here
//! ever deletes permanently: an item that cannot be trashed is reported and left where it is.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;

/// One thing to trash.
pub struct Item {
    pub path: PathBuf,
    /// Empty folders inside it in the scan. The scanner stores a folder on another filesystem as
    /// an empty folder, so these are checked for mounted volumes first.
    pub empty_dirs: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Trashed,
    /// It no longer existed: the scan was out of date.
    Gone,
    Failed(String),
}

/// What the platform calls the place removed items go to.
pub fn bin_name() -> &'static str {
    if cfg!(windows) {
        "Recycle Bin"
    } else {
        "Trash"
    }
}

/// Trash `items` in order. One message per item (its index and what happened); the channel closes
/// after the last one.
pub fn spawn(items: Vec<Item>, notify: impl Fn() + Send + 'static) -> mpsc::Receiver<(usize, Outcome)> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for (i, item) in items.iter().enumerate() {
            if tx.send((i, trash_one(item))).is_err() {
                break;
            }
            notify();
        }
        drop(tx);
        notify();
    });
    rx
}

pub fn trash_one(item: &Item) -> Outcome {
    match std::fs::symlink_metadata(&item.path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Outcome::Gone,
        Err(e) => return Outcome::Failed(reason(&e)),
        Ok(_) => {}
    }
    match holds_mount(item) {
        Ok(false) => {}
        Ok(true) => return Outcome::Failed("contains a mounted volume".into()),
        Err(e) => return Outcome::Failed(reason(&e)),
    }
    match context().delete(&item.path) {
        Ok(()) => Outcome::Trashed,
        // Removed by something else between the check and the move.
        Err(_) if std::fs::symlink_metadata(&item.path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) => Outcome::Gone,
        Err(e) => Outcome::Failed(describe(&e)),
    }
}

fn context() -> trash::TrashContext {
    #[allow(unused_mut)]
    let mut ctx = trash::TrashContext::default();
    // The system file API: no "control Finder" permission prompt. Finder's "Put Back" is not offered.
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        ctx.set_delete_method(DeleteMethod::NsFileManager);
    }
    ctx
}

fn reason(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::PermissionDenied => "permission denied".into(),
        _ => e.to_string(),
    }
}

/// The system's errors arrive wrapped in several layers of detail; keep what a person can act on.
fn describe(e: &trash::Error) -> String {
    short_reason(&e.to_string())
}

fn short_reason(text: &str) -> String {
    const MAX: usize = 140;
    let lower = text.to_lowercase();
    if lower.contains("permission") || lower.contains("not permitted") || lower.contains("access is denied") {
        return "permission denied".into();
    }
    if lower.contains("read-only") || lower.contains("read only") {
        return "the disk is read-only".into();
    }
    let line = text.lines().next().unwrap_or(text).trim();
    match line.char_indices().nth(MAX) {
        Some((cut, _)) => format!("{}…", &line[..cut]),
        None => line.to_owned(),
    }
}

/// Whether the item is, or has inside it, the root of another mounted filesystem.
#[cfg(unix)]
fn holds_mount(item: &Item) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let Some(parent) = item.path.parent() else { return Ok(true) };
    let device = std::fs::metadata(parent)?.dev();
    let other = |path: &Path| match std::fs::symlink_metadata(path) {
        Ok(m) => m.dev() != device,
        // Gone or unreadable: nothing is mounted on a folder that is not there.
        Err(_) => false,
    };
    Ok(other(&item.path) || item.empty_dirs.iter().any(|d| other(d)))
}

/// Volume mount points and junctions are reparse-point directories; a symlink that is the item
/// itself is fine to trash (only the link goes).
#[cfg(windows)]
fn holds_mount(item: &Item) -> io::Result<bool> {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    let reparse_dir = |path: &Path| std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && m.file_attributes() & REPARSE_POINT != 0);
    let me = std::fs::symlink_metadata(&item.path)?;
    let mount_point = me.is_dir() && !me.file_type().is_symlink() && me.file_attributes() & REPARSE_POINT != 0;
    Ok(mount_point || item.empty_dirs.iter().any(|d| reparse_dir(d)))
}

#[cfg(not(any(unix, windows)))]
fn holds_mount(_: &Item) -> io::Result<bool> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("roomy-trash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn item(path: PathBuf) -> Item {
        Item { path, empty_dirs: Vec::new() }
    }

    #[test]
    fn reasons_are_short_and_plain() {
        let raw = "Error during a `trash` operation: Unknown { description: \"While deleting '/x/target', `trashItemAtURL` failed: “target” couldn't be moved to the trash because you don't have permission to access it.\" }";
        assert_eq!(short_reason(raw), "permission denied");
        assert_eq!(short_reason("Read-only file system (os error 30)"), "the disk is read-only");
        assert_eq!(short_reason("no trash here\nmore detail"), "no trash here");
        let long = "é".repeat(300);
        assert_eq!(short_reason(&long).chars().count(), 141);
    }

    #[test]
    fn missing_path_counts_as_gone() {
        let dir = scratch("gone");
        assert_eq!(trash_one(&item(dir.join("never-existed"))), Outcome::Gone);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn worker_reports_every_item_in_order_then_closes() {
        let dir = scratch("order");
        let items = (0..3).map(|i| item(dir.join(format!("missing-{i}")))).collect();
        let got: Vec<_> = spawn(items, || {}).iter().collect();
        assert_eq!(got, vec![(0, Outcome::Gone), (1, Outcome::Gone), (2, Outcome::Gone)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Moves real files to the Trash; skipped where there is none (CI containers).
    #[cfg(unix)]
    #[test]
    fn trashes_a_folder_and_a_symlink_without_its_target() {
        let dir = scratch("real");
        let keep = dir.join("keep.txt");
        std::fs::write(&keep, b"keep").unwrap();
        let folder = dir.join("roomy-test-folder");
        std::fs::create_dir_all(folder.join("empty")).unwrap();
        std::fs::write(folder.join("a.txt"), b"a").unwrap();
        let link = dir.join("roomy-test-link");
        std::os::unix::fs::symlink(&keep, &link).unwrap();

        let first = trash_one(&Item { path: folder.clone(), empty_dirs: vec![folder.join("empty")] });
        if let Outcome::Failed(why) = &first {
            eprintln!("skipped: no usable Trash here ({why})");
            let _ = std::fs::remove_dir_all(dir);
            return;
        }
        assert_eq!(first, Outcome::Trashed);
        assert!(!folder.exists());
        assert_eq!(trash_one(&item(link.clone())), Outcome::Trashed);
        assert!(std::fs::symlink_metadata(&link).is_err(), "the link is gone");
        assert_eq!(std::fs::read(&keep).unwrap(), b"keep", "its target is untouched");
        let _ = std::fs::remove_dir_all(dir);
    }
}
