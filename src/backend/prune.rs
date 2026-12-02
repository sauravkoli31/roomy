//! Take items out of a scanned tree after they were removed from disk, and translate index paths
//! of the old tree to the new one.

use std::collections::HashMap;

use super::model::Node;

/// The removed paths as a trie. A terminal node is a removed item; anything below it is ignored.
#[derive(Default)]
struct Trie {
    terminal: bool,
    children: HashMap<usize, Trie>,
}

/// How the children of the folders touched by a removal moved. Folders not listed kept their order.
#[derive(Default)]
pub struct Remap {
    /// New index of each old child; None for a removed one. Empty when the order did not change.
    moved: Vec<Option<usize>>,
    /// Touched children, by old index.
    children: HashMap<usize, Remap>,
}

impl Remap {
    /// The item's index path in the new tree; None when it was removed or was inside a removed item.
    pub fn translate(&self, old: &[usize]) -> Option<Vec<usize>> {
        let (path, whole) = self.walk(old);
        whole.then_some(path)
    }

    /// The item's new index path, or that of its nearest surviving ancestor.
    pub fn nearest(&self, old: &[usize]) -> Vec<usize> {
        self.walk(old).0
    }

    fn walk(&self, old: &[usize]) -> (Vec<usize>, bool) {
        let mut out = Vec::with_capacity(old.len());
        let mut at = Some(self);
        for &i in old {
            match at {
                None => out.push(i),
                Some(map) => {
                    match map.moved.get(i) {
                        Some(Some(new)) => out.push(*new),
                        Some(None) => return (out, false),
                        None => out.push(i),
                    }
                    at = map.children.get(&i);
                }
            }
        }
        (out, true)
    }
}

/// Remove the items at `paths` from the tree. Every ancestor loses their size and file count and
/// is moved to its new place among its siblings; equal sizes keep their order. The root itself
/// (an empty path) cannot be removed, and a path inside another removed path adds nothing.
pub fn remove(root: &mut Node, paths: &[Vec<usize>]) -> Remap {
    let mut trie = Trie::default();
    for path in paths.iter().filter(|p| !p.is_empty() && root.get(p).is_some()) {
        let mut at = &mut trie;
        for &i in path {
            at = at.children.entry(i).or_default();
        }
        at.terminal = true;
    }
    prune(root, &trie).2
}

/// Returns the bytes and files taken out of `node`, and how its children moved.
fn prune(node: &mut Node, trie: &Trie) -> (u64, u32, Remap) {
    let mut remap = Remap::default();
    if trie.children.is_empty() {
        return (0, 0, remap);
    }
    let (mut bytes, mut files) = (0u64, 0u32);
    let old = std::mem::take(&mut node.children).into_vec();
    let len = old.len();
    let mut kept: Vec<(usize, Node)> = Vec::with_capacity(old.len());
    for (i, mut child) in old.into_iter().enumerate() {
        match trie.children.get(&i) {
            Some(t) if t.terminal => {
                bytes += child.size;
                files = files.saturating_add(child.files);
            }
            Some(t) => {
                let (b, f, sub) = prune(&mut child, t);
                bytes += b;
                files = files.saturating_add(f);
                remap.children.insert(i, sub);
                kept.push((i, child));
            }
            None => kept.push((i, child)),
        }
    }
    kept.sort_by(|a, b| b.1.size.cmp(&a.1.size));
    remap.moved = vec![None; len];
    for (new, (old, _)) in kept.iter().enumerate() {
        remap.moved[*old] = Some(new);
    }
    node.children = kept.into_iter().map(|k| k.1).collect();
    node.size = node.size.saturating_sub(bytes);
    node.files = node.files.saturating_sub(files);
    (bytes, files, remap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str, children: Vec<Node>) -> Node {
        let mut n = Node::dir(name.into(), 0);
        n.children = children.into();
        n.finalize();
        n
    }

    fn file(name: &str, size: u64) -> Node {
        Node::file(name.into(), size, 0)
    }

    fn names(n: &Node) -> Vec<&str> {
        n.children.iter().map(|c| &*c.name).collect()
    }

    /// root ─ big (100: x 60, y 40) , mid (50: m 50) , small (10)
    fn tree() -> Node {
        dir("root", vec![dir("big", vec![file("x", 60), file("y", 40)]), dir("mid", vec![file("m", 50)]), file("small", 10)])
    }

    #[test]
    fn removing_updates_sizes_counts_and_order() {
        let mut t = tree();
        assert_eq!(names(&t), ["big", "mid", "small"]);
        remove(&mut t, &[vec![0, 0]]); // big/x
        assert_eq!(names(&t), ["mid", "big", "small"], "big dropped below mid");
        assert_eq!((t.size, t.files), (100, 3));
        let big = &t.children[1];
        assert_eq!((big.size, big.files, names(big)), (40, 1, vec!["y"]));
    }

    #[test]
    fn paths_translate_after_reordering() {
        let mut t = tree();
        let map = remove(&mut t, &[vec![0, 0]]);
        assert_eq!(map.translate(&[]), Some(vec![]));
        assert_eq!(map.translate(&[0]), Some(vec![1]), "big moved to second place");
        assert_eq!(map.translate(&[1]), Some(vec![0]));
        assert_eq!(map.translate(&[1, 0]), Some(vec![0, 0]), "untouched folders keep their inner order");
        assert_eq!(map.translate(&[2]), Some(vec![2]));
        assert_eq!(map.translate(&[0, 1]), Some(vec![1, 0]), "y is now big's first child");
        assert_eq!(map.translate(&[0, 0]), None);
        assert_eq!(map.nearest(&[0, 0]), vec![1], "nearest survivor of big/x is big");
    }

    #[test]
    fn several_siblings_and_whole_folders_go_in_one_batch() {
        let mut t = tree();
        let map = remove(&mut t, &[vec![2], vec![0], vec![1, 0]]);
        assert_eq!(names(&t), ["mid"]);
        assert_eq!((t.size, t.files), (0, 0));
        assert_eq!(map.translate(&[1]), Some(vec![0]));
        assert_eq!(map.translate(&[0, 1]), None, "inside a removed folder");
        assert_eq!(map.nearest(&[0, 1]), Vec::<usize>::new());
        assert_eq!(map.translate(&[1, 0]), None);
    }

    #[test]
    fn nested_and_root_paths_are_ignored() {
        let mut t = tree();
        // The root, a path inside a removed folder, and a path that does not exist.
        remove(&mut t, &[vec![], vec![0], vec![0, 1], vec![9, 9]]);
        assert_eq!(names(&t), ["mid", "small"]);
        assert_eq!((t.size, t.files), (60, 2), "big's 100 bytes are subtracted once");
    }

    #[test]
    fn equal_sizes_keep_their_order() {
        let mut t = dir("r", vec![file("a", 5), file("b", 5), file("c", 5), file("d", 5)]);
        let before = names(&t).into_iter().map(str::to_owned).collect::<Vec<_>>();
        let map = remove(&mut t, &[vec![1]]);
        let expected: Vec<&str> = [0, 2, 3].iter().map(|&i| before[i].as_str()).collect();
        assert_eq!(names(&t), expected);
        assert_eq!(map.translate(&[3]), Some(vec![2]));
    }
}
