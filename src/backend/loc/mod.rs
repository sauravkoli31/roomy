//! Git repo detection and background lines-of-code counting.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use rayon::prelude::*;

mod files;
pub mod per_node;
pub mod repos;
pub mod worker;

use files::{git_files, walk_files};
pub use per_node::Lines;
pub use repos::{find_repos, jobs_for, Repo, RepoKind};
pub use worker::{LocMsg, LocResult};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub files: u64,
    pub code: u64,
    pub comments: u64,
    pub blanks: u64,
}

impl Counts {
    fn add(&mut self, o: &Counts) {
        self.files += o.files;
        self.code += o.code;
        self.comments += o.comments;
        self.blanks += o.blanks;
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepoStats {
    pub total: Counts,
    /// Sorted by code lines, largest first.
    pub languages: Vec<(String, Counts)>,
    /// Data, config and prose (JSON, Markdown, ...): counted here instead of in `total`.
    pub other: Counts,
}

/// A repo's totals plus the code lines of each counted code file (absolute paths).
pub struct RepoCount {
    pub stats: RepoStats,
    pub files: Vec<(PathBuf, u64)>,
}

/// Dependency lockfiles: huge, generated, and not worth reporting anywhere.
const LOCKFILES: &[&str] = &[
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "Cargo.lock",
    "Gemfile.lock",
    "poetry.lock",
    "Pipfile.lock",
    "composer.lock",
    "go.sum",
    "flake.lock",
    "uv.lock",
];

/// Files above this size are generated or minified; skipped.
const MAX_FILE_BYTES: u64 = 1_048_576;

fn is_skipped(path: &Path) -> bool {
    let lockfile = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| LOCKFILES.contains(&n));
    lockfile || std::fs::metadata(path).is_ok_and(|m| m.len() > MAX_FILE_BYTES)
}

/// False for data, config and prose; true for programming languages.
fn is_code(lang: tokei::LanguageType) -> bool {
    use tokei::LanguageType as L;
    !matches!(
        lang,
        L::Json | L::Yaml | L::Toml | L::Markdown | L::Text | L::Xml | L::Svg | L::Ini | L::ReStructuredText | L::AsciiDoc | L::Org
    )
}

/// Half the cores, so counting never starves the UI or the rest of the machine.
fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        rayon::ThreadPoolBuilder::new()
            .num_threads((cores / 2).max(1))
            .thread_name(|i| format!("loc-{i}"))
            .panic_handler(|_| {}) // backstop: rayon aborts the process on an unhandled spawn panic
            .build()
            .expect("loc thread pool")
    })
}

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "cancelled")
}

/// Count source lines in the repo at `dir`, skipping ignored and hidden files and the `nested` repos.
pub fn count_repo(dir: &Path, nested: &[PathBuf], cancel: &AtomicBool) -> io::Result<RepoCount> {
    std::fs::read_dir(dir)?; // surfaces "missing" and "permission denied" up front
    let files = match git_files(dir, nested) {
        Some(files) => files,
        None => walk_files(dir, nested, cancel)?,
    };
    count_files(&files, cancel)
}

fn count_files(files: &[PathBuf], cancel: &AtomicBool) -> io::Result<RepoCount> {
    let config = tokei::Config::default();
    let per_file: Vec<(&PathBuf, tokei::LanguageType, Counts)> = pool().install(|| {
        files
            .par_iter()
            .filter_map(|f| {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                if is_skipped(f) {
                    return None;
                }
                let lang = tokei::LanguageType::from_path(f, &config)?;
                let stats = lang.parse(f.clone(), &config).ok()?.stats.summarise();
                let counts = Counts { files: 1, code: stats.code as u64, comments: stats.comments as u64, blanks: stats.blanks as u64 };
                Some((f, lang, counts))
            })
            .collect()
    });
    if cancel.load(Ordering::Relaxed) {
        return Err(cancelled());
    }

    let mut by_lang: HashMap<&'static str, Counts> = HashMap::new();
    let mut total = Counts::default();
    let mut other = Counts::default();
    let mut code_files = Vec::new();
    for (f, lang, c) in &per_file {
        if is_code(*lang) {
            by_lang.entry(lang.name()).or_default().add(c);
            total.add(c);
            code_files.push(((*f).clone(), c.code));
        } else {
            other.add(c);
        }
    }
    let mut languages: Vec<(String, Counts)> = by_lang.into_iter().map(|(n, c)| (n.to_string(), c)).collect();
    languages.sort_by(|a, b| b.1.code.cmp(&a.1.code).then_with(|| a.0.cmp(&b.0)));
    Ok(RepoCount { stats: RepoStats { total, languages, other }, files: code_files })
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::AtomicBool;

    /// A fresh empty directory under the system temp dir.
    pub(super) fn fixture(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("folder-size-loc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        dir
    }

    pub(super) fn write(dir: &std::path::Path, rel: &str, text: &[u8]) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn counts_code_comments_blanks_per_language() {
        let d = fixture("basic");
        write(&d, "src/main.rs", b"// comment\nfn main() {\n\n    println!(\"hi\");\n}\n");
        write(&d, "tool.py", b"# c\nx = 1\n\ny = 2\n");
        write(&d, "notes.unknownext", b"not source\n");
        let s = count_repo(&d, &[], &AtomicBool::new(false)).unwrap().stats;
        assert_eq!(s.total, Counts { files: 2, code: 5, comments: 2, blanks: 2 });
        assert_eq!(s.languages[0], ("Rust".to_string(), Counts { files: 1, code: 3, comments: 1, blanks: 1 }));
        assert_eq!(s.languages[1], ("Python".to_string(), Counts { files: 1, code: 2, comments: 1, blanks: 1 }));
    }

    #[test]
    fn keeps_code_lines_per_counted_code_file() {
        let d = fixture("perfile");
        write(&d, "src/main.rs", b"// comment\nfn main() {\n\n    println!(\"hi\");\n}\n");
        write(&d, "tool.py", b"x = 1\n");
        write(&d, "data.json", b"{\n  \"a\": 1\n}\n");
        write(&d, "Cargo.lock", b"x = 1\n");
        let mut files = count_repo(&d, &[], &AtomicBool::new(false)).unwrap().files;
        files.sort();
        assert_eq!(files, vec![(d.join("src/main.rs"), 3), (d.join("tool.py"), 1)]);
    }

    #[test]
    fn counts_only_programming_languages() {
        let d = fixture("codeonly");
        write(&d, "main.rs", b"fn main() {}\n");
        write(&d, "data.json", b"{\n  \"a\": 1\n}\n");
        write(&d, "README.md", b"# Title\n\ntext\n");
        write(&d, "package-lock.json", b"{\n  \"lock\": true\n}\n");
        let big = "var a = 1;\n".repeat(100_000);
        assert!(big.len() > 1_048_576);
        write(&d, "bundle.js", big.as_bytes());
        let s = count_repo(&d, &[], &AtomicBool::new(false)).unwrap().stats;
        assert_eq!(s.total, Counts { files: 1, code: 1, comments: 0, blanks: 0 }, "{s:?}");
        assert_eq!(s.languages.len(), 1);
        assert_eq!(s.other.files, 2, "json and md only: {s:?}");
        assert!(s.other.code >= 3);
    }

    #[test]
    fn respects_gitignore_hidden_and_nested_repos() {
        let d = fixture("ignore");
        write(&d, ".gitignore", b"build/\n");
        write(&d, "build/gen.rs", b"fn a() {}\n");
        write(&d, ".hidden/x.rs", b"fn b() {}\n");
        write(&d, "vendor/lib/.git/HEAD", b"ref\n");
        write(&d, "vendor/lib/l.rs", b"fn c() {}\n");
        write(&d, "keep.rs", b"fn d() {}\n");
        let s = count_repo(&d, &[d.join("vendor/lib")], &AtomicBool::new(false)).unwrap().stats;
        assert_eq!(s.total.files, 1, "only keep.rs counts: {s:?}");
    }

    #[test]
    fn survives_binary_files_and_symlink_loops() {
        let d = fixture("weird");
        write(&d, "bad.rs", &[0xff, 0xfe, 0x00, b'\n', 0x80, 0x81]);
        write(&d, "ok.rs", b"fn ok() {}\n");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&d, d.join("loop")).unwrap();
        let s = count_repo(&d, &[], &AtomicBool::new(false)).unwrap().stats;
        assert!(s.total.code >= 1);
    }

    #[test]
    fn missing_folder_is_an_error() {
        let gone = std::env::temp_dir().join("folder-size-loc-does-not-exist");
        assert!(count_repo(&gone, &[], &AtomicBool::new(false)).is_err());
    }
    #[test]
    fn tracked_files_count_even_when_gitignore_matches_them() {
        // A venv-style `.gitignore` of `*` with force-added files: git still tracks them.
        let d = fixture("tracked");
        std::fs::remove_dir_all(d.join(".git")).unwrap();
        let git = |args: &[&str]| std::process::Command::new("git").arg("-C").arg(&d).args(args).output();
        if git(&["init", "-q"]).is_err() {
            eprintln!("git not installed; skipping");
            return;
        }
        write(&d, ".gitignore", b"*\n");
        write(&d, "app.py", b"x = 1\n");
        write(&d, "scratch.py", b"y = 2\n");
        assert!(git(&["add", "-f", "app.py"]).unwrap().status.success());
        let s = count_repo(&d, &[], &AtomicBool::new(false)).unwrap().stats;
        assert_eq!(s.total.files, 1, "tracked app.py counts, ignored scratch.py does not: {s:?}");
    }
    /// A real git repo (skips the test when git is missing).
    fn git_fixture(name: &str) -> Option<std::path::PathBuf> {
        let d = fixture(name);
        std::fs::remove_dir_all(d.join(".git")).unwrap();
        let ok = std::process::Command::new("git").arg("-C").arg(&d).args(["init", "-q"]).status().ok()?.success();
        ok.then_some(d)
    }

    #[test]
    fn never_runs_repo_configured_fsmonitor() {
        // An extracted archive can carry a .git/config that runs a command on every index read.
        let Some(d) = git_fixture("fsmonitor") else { return };
        let marker = d.join("PWNED");
        let cmd = format!("touch '{}'; true", marker.display());
        std::process::Command::new("git").arg("-C").arg(&d).args(["config", "core.fsmonitor", &cmd]).status().unwrap();
        write(&d, "a.rs", b"fn a() {}\n");
        count_repo(&d, &[], &AtomicBool::new(false)).unwrap();
        assert!(!marker.exists(), "counting must not execute core.fsmonitor");
    }

    #[test]
    fn git_path_respects_ignore_hidden_and_nested_repos() {
        let Some(d) = git_fixture("gitpath") else { return };
        write(&d, ".gitignore", b"build/\n");
        write(&d, "build/gen.rs", b"fn a() {}\n");
        write(&d, ".hidden/x.rs", b"fn b() {}\n");
        write(&d, "keep.rs", b"fn d() {}\n");
        let nested = d.join("vendor/lib");
        write(&d, "vendor/lib/l.rs", b"fn c() {}\n");
        std::process::Command::new("git").arg("-C").arg(&nested).args(["init", "-q"]).status().unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&d, d.join("loop")).unwrap();
        assert!(git_files(&d, std::slice::from_ref(&nested)).is_some(), "this test must exercise the git path");
        let s = count_repo(&d, &[nested], &AtomicBool::new(false)).unwrap().stats;
        assert_eq!(s.total.files, 1, "only keep.rs counts: {s:?}");
    }
}
