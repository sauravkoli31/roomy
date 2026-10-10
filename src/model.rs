/// One file or directory in the scanned tree. Children are sorted by size, largest first.
#[derive(Debug, Clone)]
pub struct Node {
    pub name: String,
    /// Allocated size on disk in bytes (whole subtree for directories).
    pub size: u64,
    /// Number of files in the subtree (1 for a file).
    pub files: u64,
    pub is_dir: bool,
    /// Last modification time as unix seconds (newest in subtree for directories).
    pub modified: i64,
    pub children: Vec<Node>,
}

impl Node {
    pub fn file(name: String, size: u64, modified: i64) -> Self {
        Self { name, size, files: 1, is_dir: false, modified, children: Vec::new() }
    }

    pub fn dir(name: String, modified: i64) -> Self {
        Self { name, size: 0, files: 0, is_dir: true, modified, children: Vec::new() }
    }

    /// Recompute aggregate values from the children and sort them by size.
    pub fn finalize(&mut self) {
        self.children.sort_unstable_by(|a, b| b.size.cmp(&a.size));
        self.size = self.children.iter().map(|c| c.size).sum();
        self.files = self.children.iter().map(|c| c.files).sum();
        self.modified = self.children.iter().map(|c| c.modified).fold(self.modified, i64::max);
    }

    pub fn get(&self, path: &[usize]) -> Option<&Node> {
        path.iter().try_fold(self, |node, &i| node.children.get(i))
    }
}
