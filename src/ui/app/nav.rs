use std::path::Path;

use super::App;
use crate::backend::model::Node;
use crate::ui::anim::Transition;

impl App {
    pub(super) fn navigate(&mut self, target: Vec<usize>) {
        if target != self.nav && self.node(&target).is_some_and(|n| n.is_dir) {
            self.anim = Some(Transition::between(&self.nav, &target));
            self.back.push(std::mem::replace(&mut self.nav, target));
            self.forward.clear();
        }
    }

    pub(super) fn go_up(&mut self) {
        if let Some((_, parent)) = self.nav.split_last() {
            self.navigate(parent.to_vec());
        }
    }

    pub(super) fn go_back(&mut self) {
        if let Some(prev) = self.back.pop() {
            self.anim = Some(Transition::between(&self.nav, &prev));
            self.forward.push(std::mem::replace(&mut self.nav, prev));
        }
    }

    pub(super) fn go_forward(&mut self) {
        if let Some(next) = self.forward.pop() {
            self.anim = Some(Transition::between(&self.nav, &next));
            self.back.push(std::mem::replace(&mut self.nav, next));
        }
    }
}

/// Resolve `target` to an index path when it is a directory inside the tree rooted at `root_path`,
/// using only lexical comparison (no filesystem access). Trailing slashes don't matter.
pub(super) fn resolve_lexical(root: &Node, root_path: &Path, target: &Path) -> Option<Vec<usize>> {
    let rel = target.strip_prefix(root_path).ok()?;
    let mut node = root;
    let mut index_path = Vec::new();
    for comp in rel.components() {
        let name = comp.as_os_str().to_string_lossy();
        let i = node.children.iter().position(|c| c.name == name)?;
        index_path.push(i);
        node = &node.children[i];
    }
    node.is_dir.then_some(index_path)
}

/// Like `resolve_lexical`, falling back to canonicalised paths for symlinked or firmlinked
/// spellings (e.g. `/var` vs `/private/var`).
pub(super) fn resolve_in_tree(root: &Node, root_path: &Path, target: &Path) -> Option<Vec<usize>> {
    resolve_lexical(root, root_path, target).or_else(|| {
        let root_path = std::fs::canonicalize(root_path).ok()?;
        let target = std::fs::canonicalize(target).ok()?;
        resolve_lexical(root, &root_path, &target)
    })
}

/// Where a sidebar click should navigate to inside the finished scan, or None when it must rescan.
/// Empty zero-byte directories are what the scanner stores for mount-point boundaries, so they count as unresolved.
pub(super) fn openable_in_tree(root: &Node, root_path: &Path, target: &Path) -> Option<Vec<usize>> {
    let index_path = resolve_in_tree(root, root_path, target)?;
    let node = root.get(&index_path)?;
    (!node.children.is_empty() || node.size > 0).then_some(index_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_zero_byte_dir_is_not_openable() {
        let mut full = Node::dir("full".into(), 0);
        full.children = vec![Node::file("f".into(), 5, 0)];
        full.finalize();
        let mut root = Node::dir("r".into(), 0);
        root.children = vec![Node::dir("mnt".into(), 0), full];
        root.finalize();
        let root_path = Path::new("/r");
        assert_eq!(openable_in_tree(&root, root_path, Path::new("/r/mnt")), None);
        let i = root.children.iter().position(|c| c.name == "full").unwrap();
        assert_eq!(openable_in_tree(&root, root_path, Path::new("/r/full")), Some(vec![i]));
    }

    fn dir(name: &str, children: Vec<Node>) -> Node {
        let mut n = Node::dir(name.into(), 0);
        n.children = children;
        n
    }

    fn tree() -> Node {
        dir("/", vec![
            dir("Users", vec![dir("x", vec![dir("Documents", vec![Node::file("a.txt".into(), 1, 0)]), dir("Desktop", vec![])])]),
            Node::file("swapfile".into(), 1, 0),
        ])
    }

    #[test]
    fn resolves_target_inside_root() {
        assert_eq!(resolve_in_tree(&tree(), Path::new("/"), Path::new("/Users/x/Documents")), Some(vec![0, 0, 0]));
        assert_eq!(resolve_in_tree(&tree(), Path::new("/"), Path::new("/Users/x/Desktop")), Some(vec![0, 0, 1]));
    }

    #[test]
    fn target_equal_to_root_is_empty_path() {
        assert_eq!(resolve_in_tree(&tree(), Path::new("/"), Path::new("/")), Some(vec![]));
    }

    #[test]
    fn target_outside_root_is_none() {
        let root = dir("x", vec![dir("Documents", vec![])]);
        assert_eq!(resolve_in_tree(&root, Path::new("/Users/x"), Path::new("/Users/y/Documents")), None);
        assert_eq!(resolve_in_tree(&root, Path::new("/Users/x"), Path::new("/Users")), None);
    }

    #[test]
    fn missing_component_is_none() {
        assert_eq!(resolve_in_tree(&tree(), Path::new("/"), Path::new("/Users/x/Downloads")), None);
    }

    #[test]
    fn file_target_is_none() {
        assert_eq!(resolve_in_tree(&tree(), Path::new("/"), Path::new("/swapfile")), None);
        assert_eq!(resolve_in_tree(&tree(), Path::new("/"), Path::new("/Users/x/Documents/a.txt")), None);
    }

    #[test]
    fn trailing_slashes_are_ignored() {
        let root = dir("x", vec![dir("Documents", vec![])]);
        assert_eq!(resolve_in_tree(&root, Path::new("/Users/x/"), Path::new("/Users/x/Documents/")), Some(vec![0]));
        assert_eq!(resolve_in_tree(&root, Path::new("/Users/x"), Path::new("/Users/x/")), Some(vec![]));
    }
}
