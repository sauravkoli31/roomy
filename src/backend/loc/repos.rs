use std::path::{Path, PathBuf};

use super::worker::Job;
use crate::backend::model::Node;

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
}
