use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::backend::model::Node;

/// Case-insensitive name search below `node`; the 500 largest matches, largest first.
pub fn search(node: &Node, query: &str) -> Vec<(Vec<usize>, u64)> {
    fn walk(node: &Node, q: &str, path: &mut Vec<usize>, heap: &mut BinaryHeap<Reverse<(u64, Vec<usize>)>>) {
        for (i, child) in node.children.iter().enumerate() {
            path.push(i);
            if child.name.to_lowercase().contains(q) {
                heap.push(Reverse((child.size, path.clone())));
                if heap.len() > 500 {
                    heap.pop();
                }
            }
            if child.is_dir {
                walk(child, q, path, heap);
            }
            path.pop();
        }
    }
    let mut heap = BinaryHeap::new();
    walk(node, &query.to_lowercase(), &mut Vec::new(), &mut heap);
    let mut out: Vec<_> = heap.into_iter().map(|Reverse((s, p))| (p, s)).collect();
    out.sort_by(|a, b| b.1.cmp(&a.1));
    out
}
