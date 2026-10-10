use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use super::cancelled;

/// Tracked files plus untracked files git doesn't ignore, straight from git. Tracked files count
/// even when a `.gitignore` pattern matches them (e.g. a venv's `*`). `None` when git is missing
/// or `dir` is not a work tree.
pub(super) fn git_files(dir: &Path, nested: &[PathBuf]) -> Option<Vec<PathBuf>> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        // Scanned folders are untrusted: a repo's own config must not run commands on index reads.
        .args(["-c", "core.fsmonitor=false"])
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let files = out
        .stdout
        .split(|&b| b == 0)
        .filter(|rel| !rel.is_empty() && !rel.ends_with(b"/"))
        .map(|rel| dir.join(String::from_utf8_lossy(rel).as_ref()))
        .filter(|p| {
            // Same rules as the walker: no hidden paths, nothing inside a nested repo.
            let rel = p.strip_prefix(dir).unwrap_or(p);
            !rel.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
                && !nested.iter().any(|n| p.starts_with(n))
        })
        .collect();
    Some(files)
}

/// Fallback when git can't answer: walk the folder honouring ignore files.
pub(super) fn walk_files(dir: &Path, nested: &[PathBuf], cancel: &AtomicBool) -> io::Result<Vec<PathBuf>> {
    let skip: Vec<PathBuf> = nested.to_vec();
    let walker = ignore::WalkBuilder::new(dir)
        .hidden(true)
        .git_ignore(true)
        .git_exclude(true)
        .git_global(true)
        .parents(false)
        .follow_links(false)
        .filter_entry(move |e| {
            let is_dir = e.file_type().is_some_and(|t| t.is_dir());
            !(is_dir && (e.file_name() == ".git" || skip.iter().any(|n| n == e.path())))
        })
        .build();
    let mut files = Vec::new();
    for entry in walker.flatten() {
        if cancel.load(Ordering::Relaxed) {
            return Err(cancelled());
        }
        if entry.file_type().is_some_and(|t| t.is_file()) {
            files.push(entry.into_path());
        }
    }
    Ok(files)
}
