//! Spread per-file code lines over the scanned tree, so every file and folder inside a repo has a count.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::backend::model::Node;

/// Code lines per absolute index path.
pub type Lines = HashMap<Vec<usize>, u64>;

/// Add each file's lines (`files` are absolute paths under `dir`, the repo at index path `repo`) to the
/// file's node and to every ancestor up to and including `top`. `top` is the repo itself, or the
/// outermost repo enclosing it, so a nested repo's lines also reach its parent repo's folders.
/// Files missing from the tree (created after the scan) and files without code lines are ignored.
pub fn node_lines(root: &Node, repo: &[usize], top: &[usize], dir: &Path, files: &[(PathBuf, u64)]) -> Lines {
    debug_assert!(repo.starts_with(top));
    let mut lines = Lines::new();
    let Some(repo_node) = root.get(repo) else { return lines };
    // Name → child index for each directory walked through, built on first use so huge folders
    // aren't scanned once per file.
    let mut by_name: HashMap<*const Node, HashMap<&str, usize>> = HashMap::new();
    let mut path = Vec::new();
    'files: for (file, code) in files {
        let Ok(rel) = file.strip_prefix(dir) else { continue };
        if *code == 0 {
            continue;
        }
        path.clear();
        path.extend_from_slice(repo);
        let mut node = repo_node;
        for part in rel.components() {
            let names = by_name
                .entry(node as *const Node)
                .or_insert_with(|| node.children.iter().enumerate().map(|(i, c)| (c.name.as_ref(), i)).collect());
            let Some(&i) = names.get(part.as_os_str().to_string_lossy().as_ref()) else { continue 'files };
            path.push(i);
            node = &node.children[i];
        }
        if node.is_dir {
            continue;
        }
        for k in top.len()..=path.len() {
            match lines.get_mut(&path[..k]) {
                Some(n) => *n += code,
                None => {
                    lines.insert(path[..k].to_vec(), *code);
                }
            }
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str, children: Vec<Node>) -> Node {
        let mut d = Node::dir(name.into(), 0);
        d.children = children.into();
        d.finalize();
        d
    }
    fn file(name: &str, size: u64) -> Node {
        Node::file(name.into(), size, 0)
    }
    fn idx(n: &Node, name: &str) -> usize {
        n.children.iter().position(|c| &*c.name == name).unwrap()
    }

    /// scan/ ─ top.rs , outer/ (repo) ─ .git/ , a.rs , src/ ─ b.rs , c.rs , vendor/ ─ lib/ (repo) ─ .git/ , l.rs
    fn tree() -> Node {
        dir("/scan", vec![
            file("top.rs", 1),
            dir("outer", vec![
                dir(".git", vec![]),
                file("a.rs", 30),
                dir("src", vec![file("b.rs", 20), file("c.rs", 10)]),
                dir("vendor", vec![dir("lib", vec![dir(".git", vec![]), file("l.rs", 5)])]),
            ]),
        ])
    }

    #[test]
    fn lines_reach_files_and_every_ancestor_up_to_the_repo_root() {
        let t = tree();
        let outer = vec![idx(&t, "outer")];
        let o = &t.children[outer[0]];
        let src = [outer.as_slice(), &[idx(o, "src")]].concat();
        let s = &o.children[src[1]];
        let d = Path::new("/scan/outer");
        let files = vec![(d.join("a.rs"), 3), (d.join("src/b.rs"), 4), (d.join("src/c.rs"), 5)];
        let lines = node_lines(&t, &outer, &outer, d, &files);
        assert_eq!(lines[&[outer.as_slice(), &[idx(o, "a.rs")]].concat()], 3);
        assert_eq!(lines[&[src.as_slice(), &[idx(s, "b.rs")]].concat()], 4);
        assert_eq!(lines[&[src.as_slice(), &[idx(s, "c.rs")]].concat()], 5);
        assert_eq!(lines[&src], 9);
        assert_eq!(lines[&outer], 12);
        assert!(!lines.contains_key(&vec![]), "nothing above the repo root");
        assert_eq!(lines.len(), 5);
    }

    #[test]
    fn nested_repo_lines_reach_the_enclosing_repos_folders() {
        let t = tree();
        let outer = vec![idx(&t, "outer")];
        let o = &t.children[outer[0]];
        let vendor = [outer.as_slice(), &[idx(o, "vendor")]].concat();
        let lib = [vendor.as_slice(), &[0]].concat();
        let d = Path::new("/scan/outer/vendor/lib");
        let lines = node_lines(&t, &lib, &outer, d, &[(d.join("l.rs"), 7)]);
        let l = &t.get(&lib).unwrap().children;
        let lrs = [lib.as_slice(), &[l.iter().position(|c| &*c.name == "l.rs").unwrap()]].concat();
        assert_eq!(lines, Lines::from([(lrs, 7), (lib, 7), (vendor, 7), (outer, 7)]));
    }

    #[test]
    fn files_missing_from_the_tree_and_zero_line_files_are_ignored() {
        let t = tree();
        let outer = vec![idx(&t, "outer")];
        let d = Path::new("/scan/outer");
        let files = vec![(d.join("new.rs"), 9), (d.join("src/gone/x.rs"), 9), (d.join("a.rs/x.rs"), 9), (d.join("src/b.rs"), 0)];
        assert!(node_lines(&t, &outer, &outer, d, &files).is_empty());
    }

    #[test]
    fn empty_input_gives_an_empty_table() {
        let t = tree();
        assert!(node_lines(&t, &[], &[], Path::new("/scan"), &[]).is_empty());
    }

    #[test]
    fn large_folders_resolve_by_name() {
        let names: Vec<String> = (0..5_000).map(|i| format!("f{i}.rs")).collect();
        let t = dir("/r", names.iter().map(|n| file(n, 1)).collect());
        let d = Path::new("/r");
        let files: Vec<(PathBuf, u64)> = names.iter().map(|n| (d.join(n), 2)).collect();
        let lines = node_lines(&t, &[], &[], d, &files);
        assert_eq!(lines[&vec![]], 10_000);
        assert_eq!(lines.len(), 5_001);
    }
}
