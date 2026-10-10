use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use super::cancelled;

/// The git to run, resolved once per process; `None` when git is unusable. On macOS `/usr/bin/git`
/// is a shim that pops up the Command Line Tools installer, so plain `git` is only used when the
/// tools are installed; otherwise the first non-shim git on PATH is run by absolute path.
fn git_program() -> Option<&'static Path> {
    static GIT: OnceLock<Option<PathBuf>> = OnceLock::new();
    GIT.get_or_init(|| {
        let succeeds = |program: &str, arg: &str| {
            Command::new(program).arg(arg).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
        };
        if cfg!(target_os = "macos") {
            if succeeds("xcode-select", "-p") {
                Some(PathBuf::from("git"))
            } else {
                non_shim_git_on_path()
            }
        } else {
            succeeds("git", "--version").then(|| PathBuf::from("git"))
        }
    })
    .as_deref()
}

fn non_shim_git_on_path() -> Option<PathBuf> {
    let shim = std::fs::canonicalize("/usr/bin/git").ok();
    let path = std::env::var_os("PATH")?;
    // Empty and relative entries would resolve against the cwd (or re-resolve "git" via PATH), so skip them.
    std::env::split_paths(&path).filter(|d| d.is_absolute()).map(|d| d.join("git")).find(|g| is_executable(g) && std::fs::canonicalize(g).ok() != shim)
}

fn is_executable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// Tracked files plus untracked files git doesn't ignore, straight from git. Tracked files count
/// even when a `.gitignore` pattern matches them (e.g. a venv's `*`). `None` when git is missing
/// or `dir` is not a work tree.
pub(super) fn git_files(dir: &Path, nested: &[PathBuf]) -> Option<Vec<PathBuf>> {
    let out = Command::new(git_program()?)
        // Counting must never write to scanned repos (e.g. refreshing the index).
        .env("GIT_OPTIONAL_LOCKS", "0")
        .arg("-C")
        .arg(dir)
        // Scanned folders are untrusted: a repo's own config must not run commands on index reads.
        .args(["-c", "core.fsmonitor=false"])
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .stderr(Stdio::null())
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
