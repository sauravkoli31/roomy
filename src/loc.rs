//! Git repo detection and background lines-of-code counting.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, OnceLock};

use eframe::egui::{self, Color32};
use rayon::prelude::*;

use crate::model::Node;
use crate::util::{format_compact, format_count};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepoKind {
    /// `.git` is a directory.
    Repo,
    /// `.git` is a file: a worktree or submodule.
    Linked,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Repo {
    /// Absolute index path from the scan root.
    pub path: Vec<usize>,
    pub kind: RepoKind,
    pub size: u64,
    /// Repos inside this one (directly or indirectly), excluded from its counts.
    pub nested: Vec<Vec<usize>>,
}

/// Every git repo in the scanned tree, parents before children. Reads nothing from disk.
pub fn find_repos(root: &Node) -> Vec<Repo> {
    let mut out = Vec::new();
    visit(root, &mut Vec::new(), &mut out);
    out
}

fn visit(node: &Node, path: &mut Vec<usize>, out: &mut Vec<Repo>) {
    let me = node.children.iter().find(|c| c.name == ".git").map(|git| {
        let kind = if git.is_dir { RepoKind::Repo } else { RepoKind::Linked };
        out.push(Repo { path: path.clone(), kind, size: node.size, nested: Vec::new() });
        out.len() - 1
    });
    let first_nested = out.len();
    for (i, child) in node.children.iter().enumerate() {
        if child.is_dir && child.name != ".git" {
            path.push(i);
            visit(child, path, out);
            path.pop();
        }
    }
    if let Some(me) = me {
        out[me].nested = out[first_nested..].iter().map(|r| r.path.clone()).collect();
    }
}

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
}

/// Half the cores, so counting never starves the UI or the rest of the machine.
fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        rayon::ThreadPoolBuilder::new()
            .num_threads((cores / 2).max(1))
            .thread_name(|i| format!("loc-{i}"))
            .build()
            .expect("loc thread pool")
    })
}

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "cancelled")
}

/// Count source lines in the repo at `dir`, skipping ignored and hidden files and the `nested` repos.
pub fn count_repo(dir: &Path, nested: &[PathBuf], cancel: &AtomicBool) -> io::Result<RepoStats> {
    std::fs::read_dir(dir)?; // surfaces "missing" and "permission denied" up front
    let files = match git_files(dir, nested) {
        Some(files) => files,
        None => walk_files(dir, nested, cancel)?,
    };
    count_files(&files, cancel)
}

/// Tracked files plus untracked files git doesn't ignore, straight from git. Tracked files count
/// even when a `.gitignore` pattern matches them (e.g. a venv's `*`). `None` when git is missing
/// or `dir` is not a work tree.
fn git_files(dir: &Path, nested: &[PathBuf]) -> Option<Vec<PathBuf>> {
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
fn walk_files(dir: &Path, nested: &[PathBuf], cancel: &AtomicBool) -> io::Result<Vec<PathBuf>> {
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

fn count_files(files: &[PathBuf], cancel: &AtomicBool) -> io::Result<RepoStats> {
    let config = tokei::Config::default();
    let per_file: Vec<(&'static str, Counts)> = pool().install(|| {
        files
            .par_iter()
            .filter_map(|f| {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                let lang = tokei::LanguageType::from_path(f, &config)?;
                let stats = lang.parse(f.clone(), &config).ok()?.stats.summarise();
                let counts = Counts { files: 1, code: stats.code as u64, comments: stats.comments as u64, blanks: stats.blanks as u64 };
                Some((lang.name(), counts))
            })
            .collect()
    });
    if cancel.load(Ordering::Relaxed) {
        return Err(cancelled());
    }

    let mut by_lang: HashMap<&'static str, Counts> = HashMap::new();
    let mut total = Counts::default();
    for (name, c) in &per_file {
        by_lang.entry(name).or_default().add(c);
        total.add(c);
    }
    let mut languages: Vec<(String, Counts)> = by_lang.into_iter().map(|(n, c)| (n.to_string(), c)).collect();
    languages.sort_by(|a, b| b.1.code.cmp(&a.1.code).then_with(|| a.0.cmp(&b.0)));
    Ok(RepoStats { total, languages })
}

pub struct Job {
    pub path: Vec<usize>,
    pub dir: PathBuf,
    pub nested: Vec<PathBuf>,
}

pub enum LocMsg {
    Counted { path: Vec<usize>, result: Result<RepoStats, String> },
    Finished,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LocResult {
    Pending,
    Counted(RepoStats),
    Failed(String),
}

fn dir_of(root_dir: &Path, root: &Node, path: &[usize]) -> PathBuf {
    let mut dir = root_dir.to_path_buf();
    for k in 1..=path.len() {
        if let Some(n) = root.get(&path[..k]) {
            dir.push(&n.name);
        }
    }
    dir
}

/// One job per repo, smallest repo first so most rows fill in quickly.
pub fn jobs_for(root_dir: &Path, root: &Node, repos: &[Repo]) -> Vec<Job> {
    let mut sorted: Vec<&Repo> = repos.iter().collect();
    sorted.sort_by_key(|r| r.size);
    sorted
        .into_iter()
        .map(|r| Job {
            path: r.path.clone(),
            dir: dir_of(root_dir, root, &r.path),
            nested: r.nested.iter().map(|n| dir_of(root_dir, root, n)).collect(),
        })
        .collect()
}

/// Count `jobs` in order on a background thread. Sends nothing once `cancel` is set.
pub fn spawn(jobs: Vec<Job>, cancel: Arc<AtomicBool>, ctx: egui::Context) -> mpsc::Receiver<LocMsg> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("loc-coordinator".into())
        .spawn(move || {
            for job in jobs {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let result = count_repo(&job.dir, &job.nested, &cancel).map_err(|e| e.to_string());
                if cancel.load(Ordering::Relaxed) || tx.send(LocMsg::Counted { path: job.path, result }).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(LocMsg::Finished);
                ctx.request_repaint();
            }
        })
        .expect("spawn loc coordinator");
    rx
}

/// Outline / Repos cell: blank for non-repos, `…` pending, `—` failed, else code lines.
pub fn cell_text(result: Option<&LocResult>) -> String {
    match result {
        None => String::new(),
        Some(LocResult::Pending) => "…".into(),
        Some(LocResult::Failed(_)) => "—".into(),
        Some(LocResult::Counted(s)) => format_count(s.total.code),
    }
}

pub fn top_languages(stats: &RepoStats, n: usize) -> String {
    stats.languages.iter().take(n).map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ")
}

/// Extra line on hover cards for repos.
pub fn hover_line(result: &LocResult) -> String {
    match result {
        LocResult::Pending => "counting lines…".into(),
        LocResult::Failed(_) => "lines of code unavailable".into(),
        LocResult::Counted(s) if s.languages.is_empty() => "no source files".into(),
        LocResult::Counted(s) => format!("{} lines of code · {}", format_count(s.total.code), top_languages(s, 2)),
    }
}

pub fn footer_text(done: usize, total: usize, code: u64, finished: bool) -> Option<String> {
    if total == 0 {
        return None;
    }
    if !finished {
        return Some(format!("Counting code · {done} / {total} repos"));
    }
    let noun = if total == 1 { "repo" } else { "repos" };
    Some(format!("{total} {noun} · {} lines of code", format_compact(code)))
}

/// A stable colour per language (FNV-1a hash into the shared palette).
pub fn language_color(name: &str) -> Color32 {
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3));
    crate::theme::PALETTE[(hash % crate::theme::PALETTE.len() as u64) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str, children: Vec<Node>) -> Node {
        let mut d = Node::dir(name.into(), 0);
        d.children = children;
        d.finalize();
        d
    }
    fn file(name: &str, size: u64) -> Node {
        Node::file(name.into(), size, 0)
    }

    #[test]
    fn finds_repos_worktrees_and_nesting() {
        // root (repo) ─ .git/ , app/ (worktree: .git file) , lib/ (plain) ─ inner/ (repo)
        let root = dir("root", vec![
            dir(".git", vec![dir("objects", vec![dir(".git", vec![])])]),
            dir("app", vec![file(".git", 1), file("main.rs", 10)]),
            dir("lib", vec![dir("inner", vec![dir(".git", vec![]), file("a.py", 5)])]),
        ]);
        let repos = find_repos(&root);
        let paths: Vec<_> = repos.iter().map(|r| (r.path.clone(), r.kind)).collect();
        let app = root.children.iter().position(|c| c.name == "app").unwrap();
        let lib = root.children.iter().position(|c| c.name == "lib").unwrap();
        assert_eq!(paths, vec![(vec![], RepoKind::Repo), (vec![app], RepoKind::Linked), (vec![lib, 0], RepoKind::Repo)]);
        // Root lists both nested repos; nothing inside .git is reported.
        assert_eq!(repos[0].nested, vec![vec![app], vec![lib, 0]]);
        assert!(repos[1].nested.is_empty());
    }

    #[test]
    fn no_repos_in_plain_tree() {
        assert!(find_repos(&dir("root", vec![dir("a", vec![file("x", 1)])])).is_empty());
    }
    use std::sync::atomic::AtomicBool;

    /// A fresh empty directory under the system temp dir.
    fn fixture(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("folder-size-loc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        dir
    }

    fn write(dir: &std::path::Path, rel: &str, text: &[u8]) {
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
        let s = count_repo(&d, &[], &AtomicBool::new(false)).unwrap();
        assert_eq!(s.total, Counts { files: 2, code: 5, comments: 2, blanks: 2 });
        assert_eq!(s.languages[0], ("Rust".to_string(), Counts { files: 1, code: 3, comments: 1, blanks: 1 }));
        assert_eq!(s.languages[1], ("Python".to_string(), Counts { files: 1, code: 2, comments: 1, blanks: 1 }));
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
        let s = count_repo(&d, &[d.join("vendor/lib")], &AtomicBool::new(false)).unwrap();
        assert_eq!(s.total.files, 1, "only keep.rs counts: {s:?}");
    }

    #[test]
    fn survives_binary_files_and_symlink_loops() {
        let d = fixture("weird");
        write(&d, "bad.rs", &[0xff, 0xfe, 0x00, b'\n', 0x80, 0x81]);
        write(&d, "ok.rs", b"fn ok() {}\n");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&d, d.join("loop")).unwrap();
        let s = count_repo(&d, &[], &AtomicBool::new(false)).unwrap();
        assert!(s.total.code >= 1);
    }

    #[test]
    fn missing_folder_is_an_error() {
        let gone = std::env::temp_dir().join("folder-size-loc-does-not-exist");
        assert!(count_repo(&gone, &[], &AtomicBool::new(false)).is_err());
    }
    #[test]
    fn jobs_are_smallest_first_with_resolved_paths() {
        let root = dir("root", vec![
            dir("big", vec![dir(".git", vec![]), file("a", 100)]),
            dir("small", vec![dir(".git", vec![]), file("b", 1)]),
        ]);
        let jobs = jobs_for(std::path::Path::new("/scan"), &root, &find_repos(&root));
        let dirs: Vec<_> = jobs.iter().map(|j| j.dir.clone()).collect();
        assert_eq!(dirs, vec![std::path::PathBuf::from("/scan/small"), std::path::PathBuf::from("/scan/big")]);
    }

    #[test]
    fn worker_streams_results_and_respects_cancel() {
        let d = fixture("worker");
        write(&d, "a.rs", b"fn a() {}\n");
        let job = || Job { path: vec![], dir: d.clone(), nested: vec![] };
        let ctx = eframe::egui::Context::default();

        let rx = spawn(vec![job()], Arc::new(AtomicBool::new(false)), ctx.clone());
        let msgs: Vec<_> = rx.iter().collect();
        assert!(matches!(&msgs[0], LocMsg::Counted { result: Ok(s), .. } if s.total.code == 1));
        assert!(matches!(msgs[1], LocMsg::Finished));

        let rx = spawn(vec![job()], Arc::new(AtomicBool::new(true)), ctx);
        assert_eq!(rx.iter().count(), 0, "a cancelled worker sends nothing");
    }

    #[test]
    fn display_text() {
        let counted = LocResult::Counted(RepoStats {
            total: Counts { files: 3, code: 128_400, comments: 0, blanks: 0 },
            languages: vec![("Rust".into(), Counts::default()), ("TypeScript".into(), Counts::default())],
        });
        assert_eq!(cell_text(None), "");
        assert_eq!(cell_text(Some(&LocResult::Pending)), "…");
        assert_eq!(cell_text(Some(&LocResult::Failed("x".into()))), "—");
        assert_eq!(cell_text(Some(&counted)), "128,400");
        assert_eq!(hover_line(&counted), "128,400 lines of code · Rust, TypeScript");
        assert_eq!(hover_line(&LocResult::Pending), "counting lines…");
        assert_eq!(footer_text(12, 40, 0, false).as_deref(), Some("Counting code · 12 / 40 repos"));
        assert_eq!(footer_text(40, 40, 1_234_567, true).as_deref(), Some("40 repos · 1.2M lines of code"));
        assert_eq!(footer_text(1, 1, 50, true).as_deref(), Some("1 repo · 50 lines of code"));
        assert_eq!(footer_text(0, 0, 0, true), None);
        assert_eq!(language_color("Rust"), language_color("Rust"));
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
        let s = count_repo(&d, &[], &AtomicBool::new(false)).unwrap();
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
        let s = count_repo(&d, &[nested], &AtomicBool::new(false)).unwrap();
        assert_eq!(s.total.files, 1, "only keep.rs counts: {s:?}");
    }
}
