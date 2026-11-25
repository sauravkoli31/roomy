/// One file or directory in the scanned tree. Children are sorted by size, largest first.
#[derive(Debug, Clone)]
pub struct Node {
    pub name: Box<str>,
    /// Allocated size on disk in bytes (whole subtree for directories).
    pub size: u64,
    /// Number of files in the subtree (1 for a file).
    pub files: u32,
    pub is_dir: bool,
    /// Last modification time as unix seconds (newest in subtree for directories).
    pub modified: i64,
    pub children: Box<[Node]>,
}

impl Node {
    pub fn file(name: String, size: u64, modified: i64) -> Self {
        Self { name: name.into(), size, files: 1, is_dir: false, modified, children: Box::default() }
    }

    pub fn dir(name: String, modified: i64) -> Self {
        Self { name: name.into(), size: 0, files: 0, is_dir: true, modified, children: Box::default() }
    }

    /// Recompute aggregate values from the children and sort them by size.
    pub fn finalize(&mut self) {
        self.children.sort_unstable_by(|a, b| b.size.cmp(&a.size));
        self.size = self.children.iter().map(|c| c.size).sum();
        self.files = self.children.iter().fold(0, |sum, c| sum.saturating_add(c.files));
        self.modified = self.children.iter().map(|c| c.modified).fold(self.modified, i64::max);
    }

    pub fn get(&self, path: &[usize]) -> Option<&Node> {
        path.iter().try_fold(self, |node, &i| node.children.get(i))
    }
}
