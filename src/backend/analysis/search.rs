use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::backend::model::Node;

pub const MAX_RESULTS: usize = 500;

/// Case-insensitive name search below `node`; the 500 largest matches, largest first.
pub fn search(node: &Node, query: &str) -> Vec<(Vec<usize>, u64)> {
    fn walk(node: &Node, q: &Query, path: &mut Vec<usize>, heap: &mut BinaryHeap<Reverse<(u64, Vec<usize>)>>) {
        for (i, child) in node.children.iter().enumerate() {
            path.push(i);
            if q.matches(&child.name) {
                // Only clone the path for items that will stay in the heap. Ties on size are
                // broken by path, as the heap orders them.
                let enters = heap.len() < MAX_RESULTS
                    || heap.peek().is_some_and(|Reverse((min, min_path))| (child.size, path.as_slice()) > (*min, min_path.as_slice()));
                if enters {
                    heap.push(Reverse((child.size, path.clone())));
                    if heap.len() > MAX_RESULTS {
                        heap.pop();
                    }
                }
            }
            if child.is_dir {
                walk(child, q, path, heap);
            }
            path.pop();
        }
    }
    let mut heap = BinaryHeap::new();
    walk(node, &Query::new(query), &mut Vec::new(), &mut heap);
    // Ascending order of `Reverse` is descending (size, path).
    heap.into_sorted_vec().into_iter().map(|Reverse((s, p))| (p, s)).collect()
}

struct Query {
    lower: String,
    ascii: bool,
}

impl Query {
    fn new(query: &str) -> Self {
        Self { lower: query.to_lowercase(), ascii: query.is_ascii() }
    }

    /// Same result as `name.to_lowercase().contains(&self.lower)`. For an ASCII query the name
    /// bytes are compared in place; a non-ASCII name that fails that test still gets the full
    /// Unicode lowercasing, since some non-ASCII letters lowercase to ASCII (e.g. the Kelvin sign).
    fn matches(&self, name: &str) -> bool {
        if self.ascii {
            contains_ascii_ci(name.as_bytes(), self.lower.as_bytes()) || (!name.is_ascii() && name.to_lowercase().contains(&self.lower))
        } else {
            name.to_lowercase().contains(&self.lower)
        }
    }
}

/// Whether `hay` contains `needle` (lowercase ASCII), ignoring ASCII case.
fn contains_ascii_ci(hay: &[u8], needle: &[u8]) -> bool {
    let Some((&first, rest)) = needle.split_first() else { return true };
    if hay.len() < needle.len() {
        return false;
    }
    (0..=hay.len() - needle.len()).any(|i| hay[i].to_ascii_lowercase() == first && hay[i + 1..i + needle.len()].eq_ignore_ascii_case(rest))
}
