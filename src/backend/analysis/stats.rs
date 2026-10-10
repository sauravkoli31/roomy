//! File-type breakdown and largest-files views. Both are computed once per folder and cached.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use crate::backend::filetype::{extension_of, Category};
use crate::backend::model::Node;

const TOP_FILES: usize = 200;

pub struct Stats {
    pub total: u64,
    /// (category, bytes, files), largest first.
    pub categories: Vec<(Category, u64, u64)>,
    /// (extension, bytes, files), largest first.
    pub extensions: Vec<(String, u64, u64)>,
    /// (path relative to the scanned node, bytes), largest first.
    pub top_files: Vec<(Vec<usize>, u64)>,
}

impl Stats {
    pub fn compute(node: &Node) -> Self {
        let mut cats: HashMap<Category, (u64, u64)> = HashMap::new();
        let mut exts: HashMap<String, (u64, u64)> = HashMap::new();
        let mut heap: BinaryHeap<Reverse<(u64, Vec<usize>)>> = BinaryHeap::new();
        walk(node, &mut Vec::new(), &mut String::new(), &mut cats, &mut exts, &mut heap);

        let mut categories: Vec<_> = cats.into_iter().map(|(c, (b, f))| (c, b, f)).collect();
        categories.sort_by(|a, b| b.1.cmp(&a.1));
        let mut extensions: Vec<_> = exts.into_iter().map(|(e, (b, f))| (e, b, f)).collect();
        extensions.sort_by(|a, b| b.1.cmp(&a.1));
        let mut top_files: Vec<_> = heap.into_iter().map(|Reverse((s, p))| (p, s)).collect();
        top_files.sort_by(|a, b| b.1.cmp(&a.1));
        Self { total: node.size, categories, extensions, top_files }
    }
}

type Tally<K> = HashMap<K, (u64, u64)>;

/// `ext` is a scratch buffer for the lowercased extension, reused across files.
fn walk(node: &Node, path: &mut Vec<usize>, ext: &mut String, cats: &mut Tally<Category>, exts: &mut Tally<String>, heap: &mut BinaryHeap<Reverse<(u64, Vec<usize>)>>) {
    for (i, child) in node.children.iter().enumerate() {
        path.push(i);
        if child.is_dir {
            walk(child, path, ext, cats, exts, heap);
        } else {
            ext.clear();
            ext.push_str(extension_of(&child.name).unwrap_or("(none)"));
            ext.make_ascii_lowercase();
            let c = cats.entry(Category::of_ext(ext, false)).or_default();
            c.0 += child.size;
            c.1 += 1;
            if let Some(e) = exts.get_mut(ext.as_str()) {
                e.0 += child.size;
                e.1 += 1;
            } else {
                exts.insert(ext.clone(), (child.size, 1));
            }
            if heap.len() < TOP_FILES {
                heap.push(Reverse((child.size, path.clone())));
            } else if heap.peek().is_some_and(|Reverse((min, _))| child.size > *min) {
                heap.pop();
                heap.push(Reverse((child.size, path.clone())));
            }
        }
        path.pop();
    }
}
