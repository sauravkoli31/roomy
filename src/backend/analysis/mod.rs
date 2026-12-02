pub mod cleanup;
pub mod search;
pub mod stats;
pub mod type_files;

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::search::search;
    use super::stats::Stats;
    use super::type_files::{files_of_type, TypeFilter};
    use crate::backend::filetype::{extension, Category};
    use crate::backend::model::Node;

    /// A deterministic tree of a few thousand nodes with mixed-case, non-ASCII and extensionless
    /// names, and sizes from a small range so that many sizes tie.
    fn tree() -> Node {
        const NAMES: [&str; 16] = [
            "Report.PDF", "photo.jpg", "IMG_0001.JPG", "Makefile", ".hidden", "archive.tar.GZ", "Straße.txt",
            "ÄRGER.Md", "\u{212A}elvin.rs", "\u{130}stanbul.png", "naïve.Rs", "x.(NONE)", "data.verylongextension",
            "MiXeD.TxT", "café.MOV", "ǅungla.c",
        ];
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        fn build(depth: u32, next: &mut dyn FnMut() -> u64) -> Node {
            let mut dir = Node::dir(format!("Dir{}", next() % 50), 0);
            let mut kids = Vec::new();
            for _ in 0..(next() % 30 + 10) {
                if depth < 4 && next() % 5 == 0 {
                    kids.push(build(depth + 1, next));
                } else {
                    let name = format!("{}{}", next() % 7, NAMES[(next() % NAMES.len() as u64) as usize]);
                    kids.push(Node::file(name, next() % 40 * 4096, 0));
                }
            }
            dir.children = kids.into();
            dir.finalize();
            dir
        }
        build(0, &mut next)
    }

    /// Every node below `node` as (path, node), depth first.
    fn all<'a>(node: &'a Node, path: &mut Vec<usize>, out: &mut Vec<(Vec<usize>, &'a Node)>) {
        for (i, child) in node.children.iter().enumerate() {
            path.push(i);
            out.push((path.clone(), child));
            all(child, path, out);
            path.pop();
        }
    }

    #[test]
    fn search_matches_reference() {
        let root = tree();
        let mut nodes = Vec::new();
        all(&root, &mut Vec::new(), &mut nodes);
        assert!(nodes.len() > 2000, "tree too small: {}", nodes.len());
        for query in ["e", "E", "k", "i", "rs", "PDF", ".txt", "dir1", "ß", "Ä", "ss", "ǆ", "é", "\u{212A}", "zzz"] {
            let q = query.to_lowercase();
            let mut want: Vec<(Vec<usize>, u64)> =
                nodes.iter().filter(|(_, n)| n.name.to_lowercase().contains(&q)).map(|(p, n)| (p.clone(), n.size)).collect();
            // The 500 largest by (size, path), largest first.
            want.sort_by(|a, b| (b.1, &b.0).cmp(&(a.1, &a.0)));
            want.truncate(500);
            assert_eq!(search(&root, query), want, "query {query:?}");
        }
    }

    #[test]
    fn stats_match_reference() {
        let root = tree();
        let mut nodes = Vec::new();
        all(&root, &mut Vec::new(), &mut nodes);
        let mut cats: HashMap<Category, (u64, u64)> = HashMap::new();
        let mut exts: HashMap<String, (u64, u64)> = HashMap::new();
        let mut files = Vec::new();
        for (path, n) in nodes.iter().filter(|(_, n)| !n.is_dir) {
            let c = cats.entry(Category::of(&n.name, false)).or_default();
            c.0 += n.size;
            c.1 += 1;
            let e = exts.entry(extension(&n.name)).or_default();
            e.0 += n.size;
            e.1 += 1;
            files.push((path.clone(), n.size));
        }

        let stats = Stats::compute(&root);
        assert_eq!(stats.total, root.size);
        let got_cats: HashMap<_, _> = stats.categories.iter().map(|&(c, b, f)| (c, (b, f))).collect();
        assert_eq!(got_cats.len(), stats.categories.len());
        assert_eq!(got_cats, cats);
        let got_exts: HashMap<_, _> = stats.extensions.iter().map(|(e, b, f)| (e.clone(), (*b, *f))).collect();
        assert_eq!(got_exts.len(), stats.extensions.len());
        assert_eq!(got_exts, exts);
        assert!(stats.categories.windows(2).all(|w| w[0].1 >= w[1].1));
        assert!(stats.extensions.windows(2).all(|w| w[0].1 >= w[1].1));

        // Ties on size may pick either file, so compare the sizes and check each path.
        files.sort_by(|a, b| b.1.cmp(&a.1));
        let want: Vec<u64> = files.iter().take(200).map(|f| f.1).collect();
        let got: Vec<u64> = stats.top_files.iter().map(|f| f.1).collect();
        assert_eq!(got, want);
        assert!(stats.top_files.iter().all(|(p, s)| root.get(p).is_some_and(|n| !n.is_dir && n.size == *s)));
    }

    #[test]
    fn files_of_type_match_stats_rows() {
        let root = tree();
        let stats = Stats::compute(&root);
        let mut nodes = Vec::new();
        all(&root, &mut Vec::new(), &mut nodes);
        let files: Vec<(Vec<usize>, &Node)> = nodes.into_iter().filter(|(_, n)| !n.is_dir).collect();
        assert!(stats.categories.len() > 3 && stats.extensions.len() > 10);
        assert!(stats.extensions.iter().any(|(e, _, _)| e == "(none)"));

        let check = |filter: TypeFilter, bytes: u64, count: u64, matches: &dyn Fn(&Node) -> bool| {
            let got = files_of_type(&root, &filter);
            assert_eq!((got.bytes, got.files), (bytes, count), "{filter:?}");
            let mut want: Vec<(Vec<usize>, u64)> = files.iter().filter(|(_, n)| matches(n)).map(|(p, n)| (p.clone(), n.size)).collect();
            want.sort_by(|a, b| (b.1, &b.0).cmp(&(a.1, &a.0)));
            want.truncate(500);
            assert_eq!(got.items, want, "{filter:?}");
        };
        for &(cat, bytes, count) in &stats.categories {
            check(TypeFilter::Category(cat), bytes, count, &|n| Category::of(&n.name, false) == cat);
        }
        for (ext, bytes, count) in &stats.extensions {
            check(TypeFilter::Extension(ext.clone()), *bytes, *count, &|n| extension(&n.name) == *ext);
        }
        // Some type has more than 500 files, so the cap and the total are both exercised.
        assert!(stats.extensions.iter().any(|e| e.2 > 500));
    }

    #[test]
    fn files_of_type_without_matches_is_empty() {
        let root = tree();
        for filter in [TypeFilter::Extension("nope".into()), TypeFilter::Extension("PDF".into()), TypeFilter::Category(Category::Folder)] {
            let got = files_of_type(&root, &filter);
            assert!(got.items.is_empty() && got.files == 0 && got.bytes == 0, "{filter:?}");
        }
    }

    #[test]
    fn extension_of_keeps_case() {
        use crate::backend::filetype::extension_of;
        assert_eq!(extension_of("Report.PDF"), Some("PDF"));
        assert_eq!(extension_of(".hidden"), None);
        assert_eq!(extension_of("Makefile"), None);
        assert_eq!(extension_of("data.verylongextension"), None);
        assert_eq!(extension("Report.PDF"), "pdf");
        assert_eq!(extension("Makefile"), "(none)");
        assert_eq!(Category::of_ext("pdf", false), Category::Document);
        assert_eq!(Category::of_ext("app", true), Category::Application);
        assert_eq!(Category::of("Photos.APP", true), Category::Application);
    }
}
