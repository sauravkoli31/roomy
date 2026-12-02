//! Find things below a folder that can be removed to get space back: build output, dependency
//! folders, caches. Works on the scanned tree and the absolute path only; nothing is read from disk.
//!
//! A rule needs evidence next to the name (a `target` folder only counts beside a `Cargo.toml`), so
//! a folder that merely shares a name with build output is never offered. Missing something is
//! acceptable; calling something safe that is not rebuildable is not.

use std::path::{Path, PathBuf};

use crate::backend::model::Node;

/// Matches smaller than this are not worth listing.
pub const MIN_SIZE: u64 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    Build,
    Deps,
    Caches,
    Review,
}

impl Group {
    pub const ALL: [Group; 4] = [Group::Build, Group::Deps, Group::Caches, Group::Review];

    pub fn label(self) -> &'static str {
        match self {
            Group::Build => "Build output",
            Group::Deps => "Dependencies",
            Group::Caches => "Caches",
            Group::Review => "Review first",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// Index path relative to the searched folder.
    pub path: Vec<usize>,
    /// The same path as names, e.g. `web/node_modules`.
    pub name: String,
    pub group: Group,
    pub kind: &'static str,
    /// Recreated automatically by the tool or app that owns it. Otherwise the user must look first.
    pub safe: bool,
    pub size: u64,
}

/// Folders recognised by name when a sibling proves what they are: (name, sibling, group, kind).
const BESIDE: &[(&str, &[&str], Group, &str)] = &[
    ("target", &["Cargo.toml"], Group::Build, "Rust build output"),
    (".next", &["package.json"], Group::Build, "Next.js build output"),
    (".nuxt", &["package.json"], Group::Build, "Nuxt build output"),
    (".svelte-kit", &["package.json"], Group::Build, "SvelteKit build output"),
    (".parcel-cache", &["package.json"], Group::Build, "Parcel cache"),
    (".turbo", &["package.json"], Group::Build, "Turborepo cache"),
    ("build", &["build.gradle", "build.gradle.kts"], Group::Build, "Gradle build output"),
    (".gradle", &["build.gradle", "build.gradle.kts"], Group::Build, "Gradle project cache"),
    (".dart_tool", &["pubspec.yaml"], Group::Build, "Dart tool cache"),
    ("node_modules", &["package.json"], Group::Deps, "Node packages"),
    ("Pods", &["Podfile"], Group::Deps, "CocoaPods"),
];

/// Folders whose name alone is unmistakable.
const BY_NAME: &[(&str, &str)] = &[
    ("__pycache__", "Python cache"),
    (".pytest_cache", "Python cache"),
    (".mypy_cache", "Python cache"),
    (".ruff_cache", "Python cache"),
    (".tox", "Python cache"),
];

/// Folders under the home folder whose every child is a match: (path, group, kind, safe).
const HOME_CHILDREN: &[(&str, Group, &str, bool)] = &[
    ("Library/Caches", Group::Caches, "App cache", true),
    (".cache", Group::Caches, "App cache", true),
    ("Library/Developer/Xcode/Archives", Group::Review, "Xcode archive", false),
    ("Library/Developer/Xcode/iOS DeviceSupport", Group::Review, "iOS device support", false),
    ("Library/Application Support/MobileSync/Backup", Group::Review, "Device backup", false),
];

/// Folders under the home folder that are a match themselves.
const HOME_EXACT: &[(&str, &str)] =
    &[(".npm/_cacache", "npm cache"), (".gradle/caches", "Gradle cache"), (".cargo/registry/cache", "Cargo download cache")];

const INSTALLERS: &[&str] = &["dmg", "pkg", "iso", "xip", "msi", "exe"];

/// The user's home folder, for the rules that name `~`.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Everything reclaimable below `node`, whose absolute path is `dir`. Ordered by group, largest
/// first within a group. A match is not searched further.
pub fn find(node: &Node, dir: &Path, home: Option<&Path>) -> Vec<Match> {
    let mut finder = Finder { home, dir: dir.to_path_buf(), path: Vec::new(), names: Vec::new(), out: Vec::new() };
    finder.visit(node);
    let mut out = finder.out;
    out.sort_by(|a, b| a.group.cmp(&b.group).then(b.size.cmp(&a.size)));
    out
}

struct Finder<'a> {
    home: Option<&'a Path>,
    /// Absolute path of the folder being visited.
    dir: PathBuf,
    path: Vec<usize>,
    names: Vec<&'a str>,
    out: Vec<Match>,
}

impl<'a> Finder<'a> {
    fn visit(&mut self, node: &'a Node) {
        let whole = self.children_rule();
        let downloads = self.home.is_some_and(|h| self.dir == h.join("Downloads"));
        let has = |names: &[&str]| node.children.iter().any(|c| !c.is_dir && names.contains(&&*c.name));
        for (i, child) in node.children.iter().enumerate() {
            // Sorted by size: nothing after this one is large enough, here or below.
            if child.size < MIN_SIZE {
                break;
            }
            let found = match whole {
                Some(rule) => Some(rule),
                None if child.is_dir => self.folder_rule(child, node, &has),
                None => (downloads && is_installer(&child.name)).then_some((Group::Review, "Installer", false)),
            };
            self.path.push(i);
            self.names.push(&child.name);
            match found {
                Some((group, kind, safe)) => {
                    self.out.push(Match { path: self.path.clone(), name: self.names.join("/"), group, kind, safe, size: child.size });
                }
                None if child.is_dir => {
                    self.dir.push(&*child.name);
                    self.visit(child);
                    self.dir.pop();
                }
                None => {}
            }
            self.path.pop();
            self.names.pop();
        }
    }

    /// The rule that makes every child of the current folder a match.
    fn children_rule(&self) -> Option<(Group, &'static str, bool)> {
        if self.dir.ends_with("Library/Developer/Xcode/DerivedData") {
            return Some((Group::Build, "Xcode build data", true));
        }
        let home = self.home?;
        HOME_CHILDREN.iter().find(|(rel, ..)| self.dir == home.join(rel)).map(|&(_, group, kind, safe)| (group, kind, safe))
    }

    fn folder_rule(&self, child: &Node, parent: &Node, has_sibling: &dyn Fn(&[&str]) -> bool) -> Option<(Group, &'static str, bool)> {
        let name = &*child.name;
        if let Some(&(_, kind)) = BY_NAME.iter().find(|(n, _)| *n == name) {
            return Some((Group::Build, kind, true));
        }
        if let Some(&(_, _, group, kind)) = BESIDE.iter().find(|(n, beside, ..)| *n == name && has_sibling(beside)) {
            return Some((group, kind, true));
        }
        if matches!(name, ".venv" | "venv") && child.children.iter().any(|c| !c.is_dir && &*c.name == "pyvenv.cfg") {
            return Some((Group::Deps, "Python environment", true));
        }
        if name == ".terraform" && parent.children.iter().any(|c| !c.is_dir && c.name.ends_with(".tf")) {
            return Some((Group::Deps, "Terraform providers", true));
        }
        let home = self.home?;
        let full = self.dir.join(name);
        HOME_EXACT.iter().find(|(rel, _)| full == home.join(rel)).map(|&(_, kind)| (Group::Caches, kind, true))
    }
}

fn is_installer(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && INSTALLERS.iter().any(|i| ext.eq_ignore_ascii_case(i)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;

    fn dir(name: &str, children: Vec<Node>) -> Node {
        let mut n = Node::dir(name.into(), 0);
        n.children = children.into();
        n.finalize();
        n
    }

    fn file(name: &str, size: u64) -> Node {
        Node::file(name.into(), size, 0)
    }

    /// A folder holding one file of `size` bytes.
    fn full(name: &str, size: u64) -> Node {
        dir(name, vec![file("blob", size)])
    }

    /// (name, kind, safe) of everything found below `root` at `/scan`, with home at `/home/u`.
    fn found(root: &Node) -> Vec<(String, &'static str, bool)> {
        find(root, Path::new("/scan"), Some(Path::new("/home/u"))).into_iter().map(|m| (m.name, m.kind, m.safe)).collect()
    }

    #[test]
    fn folders_beside_their_evidence_match() {
        for &(name, beside, _, kind) in BESIDE {
            for evidence in beside {
                let with = dir("r", vec![dir("proj", vec![full(name, 5 * MB), file(evidence, 10)])]);
                assert_eq!(found(&with), vec![(format!("proj/{name}"), kind, true)], "{name} beside {evidence}");
            }
            let without = dir("r", vec![dir("proj", vec![full(name, 5 * MB), file("README.md", 10)])]);
            assert_eq!(found(&without), vec![], "{name} without evidence");
            // The evidence must be a file, and the match a folder.
            let dir_evidence = dir("r", vec![dir("proj", vec![full(name, 5 * MB), dir(beside[0], vec![])])]);
            assert_eq!(found(&dir_evidence), vec![], "{name} beside a folder named like its evidence");
            let as_file = dir("r", vec![dir("proj", vec![file(name, 5 * MB), file(beside[0], 10)])]);
            assert_eq!(found(&as_file), vec![], "a file called {name}");
        }
    }

    #[test]
    fn python_caches_match_by_name_alone() {
        for &(name, kind) in BY_NAME {
            let root = dir("r", vec![dir("pkg", vec![full(name, 2 * MB)])]);
            assert_eq!(found(&root), vec![(format!("pkg/{name}"), kind, true)]);
        }
    }

    #[test]
    fn virtualenvs_need_their_config_inside() {
        for name in [".venv", "venv"] {
            let with = dir("r", vec![dir(name, vec![file("pyvenv.cfg", 10), file("lib", 3 * MB)])]);
            assert_eq!(found(&with), vec![(name.to_owned(), "Python environment", true)]);
            assert_eq!(found(&dir("r", vec![full(name, 3 * MB)])), vec![]);
        }
    }

    #[test]
    fn terraform_needs_a_tf_file_beside_it() {
        let with = dir("r", vec![full(".terraform", 3 * MB), file("network.tf", 10)]);
        assert_eq!(found(&with), vec![(".terraform".into(), "Terraform providers", true)]);
        assert_eq!(found(&dir("r", vec![full(".terraform", 3 * MB)])), vec![]);
    }

    #[test]
    fn matched_folders_are_not_searched_further() {
        let inner = dir("pkg", vec![full("node_modules", 2 * MB), file("package.json", 10)]);
        let root = dir("r", vec![dir("node_modules", vec![inner]), file("package.json", 10)]);
        assert_eq!(found(&root), vec![("node_modules".into(), "Node packages", true)]);
    }

    #[test]
    fn matches_under_one_megabyte_are_left_out() {
        let root = dir("r", vec![full("target", MB - 1), file("Cargo.toml", 10)]);
        assert_eq!(found(&root), vec![]);
        let root = dir("r", vec![full("target", MB), file("Cargo.toml", 10)]);
        assert_eq!(found(&root).len(), 1);
    }

    #[test]
    fn derived_data_children_match_wherever_the_folder_is() {
        let dd = dir("DerivedData", vec![full("App-abc", 9 * MB), full("Lib-def", 2 * MB), full("tiny", 10)]);
        let root = dir("r", vec![dir("Library", vec![dir("Developer", vec![dir("Xcode", vec![dd])])])]);
        let names: Vec<_> = found(&root).into_iter().map(|m| m.0).collect();
        assert_eq!(names, ["Library/Developer/Xcode/DerivedData/App-abc", "Library/Developer/Xcode/DerivedData/Lib-def"]);
        // A folder that is merely called DerivedData is not one.
        let other = dir("r", vec![dir("DerivedData", vec![full("App-abc", 9 * MB)])]);
        assert_eq!(found(&other), vec![]);
    }

    /// A home folder with caches, installers and backups.
    fn home() -> Node {
        dir("u", vec![
            dir("Library", vec![
                dir("Caches", vec![full("Homebrew", 3 * MB), full("com.app", 2 * MB)]),
                dir("Developer", vec![dir("Xcode", vec![dir("Archives", vec![full("2026-01-01", 4 * MB)])])]),
            ]),
            dir(".cache", vec![full("pip", 2 * MB)]),
            dir(".npm", vec![full("_cacache", 5 * MB), full("_logs", 2 * MB)]),
            dir(".cargo", vec![dir("registry", vec![full("cache", 6 * MB), full("src", 6 * MB)])]),
            dir("Downloads", vec![file("Xcode.XIP", 7 * MB), file("movie.mp4", 9 * MB), dir("sub", vec![file("old.dmg", 3 * MB)])]),
            dir("Documents", vec![dir("Caches", vec![full("x", 8 * MB)]), file("setup.exe", 2 * MB)]),
        ])
    }

    fn summary(matches: &[Match]) -> Vec<(&str, Group, bool)> {
        matches.iter().map(|m| (m.name.as_str(), m.group, m.safe)).collect()
    }

    #[test]
    fn home_rules_match_only_at_their_place_under_home() {
        let matches = find(&home(), Path::new("/home/u"), Some(Path::new("/home/u")));
        assert_eq!(summary(&matches), vec![
            (".cargo/registry/cache", Group::Caches, true),
            (".npm/_cacache", Group::Caches, true),
            ("Library/Caches/Homebrew", Group::Caches, true),
            ("Library/Caches/com.app", Group::Caches, true),
            (".cache/pip", Group::Caches, true),
            ("Downloads/Xcode.XIP", Group::Review, false),
            ("Library/Developer/Xcode/Archives/2026-01-01", Group::Review, false),
        ]);
        // The same tree somewhere else is somebody's data, not this user's caches.
        assert_eq!(find(&home(), Path::new("/backup/u"), Some(Path::new("/home/u"))), vec![]);
        assert_eq!(find(&home(), Path::new("/home/u"), None), vec![]);
    }

    #[test]
    fn home_rules_work_from_any_scan_root() {
        // Scanning above home.
        let above = dir("/", vec![dir("home", vec![home()])]);
        let matches = find(&above, Path::new("/"), Some(Path::new("/home/u")));
        assert_eq!(matches.len(), 7);
        assert!(matches.iter().all(|m| m.name.starts_with("home/u/")));
        // Scanning ~/Library/Caches itself: its children are the matches.
        let caches = dir("Caches", vec![full("Homebrew", 3 * MB)]);
        let matches = find(&caches, Path::new("/home/u/Library/Caches"), Some(Path::new("/home/u")));
        assert_eq!(summary(&matches), vec![("Homebrew", Group::Caches, true)]);
        assert_eq!(matches[0].path, vec![0]);
    }

    #[test]
    fn results_are_grouped_then_largest_first_with_index_paths() {
        let root = dir("r", vec![
            dir("a", vec![full("node_modules", 9 * MB), full("target", 2 * MB), file("package.json", 1), file("Cargo.toml", 1)]),
            dir("b", vec![full("target", 5 * MB), file("Cargo.toml", 1)]),
        ]);
        let matches = find(&root, Path::new("/scan"), None);
        assert_eq!(summary(&matches), vec![("b/target", Group::Build, true), ("a/target", Group::Build, true), ("a/node_modules", Group::Deps, true)]);
        for m in &matches {
            let node = root.get(&m.path).unwrap();
            assert_eq!((node.size, &*node.name), (m.size, m.name.rsplit('/').next().unwrap()));
        }
    }

    #[test]
    fn installers_are_recognised_by_extension() {
        assert!(is_installer("a.dmg") && is_installer("Setup.EXE") && is_installer("x.y.pkg"));
        assert!(!is_installer("dmg") && !is_installer(".dmg") && !is_installer("notes.txt"));
    }
}
