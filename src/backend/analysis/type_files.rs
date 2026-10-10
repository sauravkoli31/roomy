use std::cmp::Reverse;
use std::collections::BinaryHeap;

use super::search::MAX_RESULTS;
use crate::backend::filetype::{extension_of, Category};
use crate::backend::model::Node;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeFilter {
    Category(Category),
    /// Lowercase, or "(none)" for files without an extension.
    Extension(String),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct TypeFiles {
    /// The largest matching files, largest first, as paths relative to the searched folder.
    pub items: Vec<(Vec<usize>, u64)>,
    pub files: u64,
    pub bytes: u64,
}

/// The files below `node` of one type, using the rules behind `Stats::compute`: the lowercased
/// extension (or "(none)") decides the extension and, through `Category::of_ext`, the category.
/// Keeps the 500 largest, largest first; `files` and `bytes` count every match.
pub fn files_of_type(node: &Node, filter: &TypeFilter) -> TypeFiles {
    fn walk(node: &Node, filter: &TypeFilter, path: &mut Vec<usize>, ext: &mut String, heap: &mut BinaryHeap<Reverse<(u64, Vec<usize>)>>, out: &mut TypeFiles) {
        for (i, child) in node.children.iter().enumerate() {
            path.push(i);
            if child.is_dir {
                walk(child, filter, path, ext, heap, out);
            } else {
                ext.clear();
                ext.push_str(extension_of(&child.name).unwrap_or("(none)"));
                ext.make_ascii_lowercase();
                let matches = match filter {
                    TypeFilter::Category(c) => Category::of_ext(ext, false) == *c,
                    TypeFilter::Extension(e) => e == ext,
                };
                if matches {
                    out.files += 1;
                    out.bytes += child.size;
                    // Ties on size are broken by path, as in `search`.
                    let enters = heap.len() < MAX_RESULTS
                        || heap.peek().is_some_and(|Reverse((min, min_path))| (child.size, path.as_slice()) > (*min, min_path.as_slice()));
                    if enters {
                        heap.push(Reverse((child.size, path.clone())));
                        if heap.len() > MAX_RESULTS {
                            heap.pop();
                        }
                    }
                }
            }
            path.pop();
        }
    }
    let mut heap = BinaryHeap::new();
    let mut out = TypeFiles::default();
    walk(node, filter, &mut Vec::new(), &mut String::new(), &mut heap, &mut out);
    out.items = heap.into_sorted_vec().into_iter().map(|Reverse((s, p))| (p, s)).collect();
    out
}
