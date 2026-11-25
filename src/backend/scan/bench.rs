//! Scan benchmark. Run with:
//! ROOMY_BENCH_PATH=<dir> ROOMY_BENCH_RUNS=5 cargo test --release bench_scan -- --ignored --nocapture
use std::sync::Arc;
use std::time::Instant;

use super::*;

fn heap_in_use() -> usize {
    unsafe {
        let mut s: libc::malloc_statistics_t = std::mem::zeroed();
        libc::malloc_zone_statistics(std::ptr::null_mut(), &mut s);
        s.size_in_use
    }
}

fn rusage() -> (f64, f64, u64) {
    unsafe {
        let mut u: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut u);
        let t = |tv: libc::timeval| tv.tv_sec as f64 + tv.tv_usec as f64 / 1e6;
        (t(u.ru_utime), t(u.ru_stime), u.ru_maxrss as u64)
    }
}

fn count(n: &Node) -> u64 {
    1 + n.children.iter().map(count).sum::<u64>()
}

#[test]
#[ignore]
fn bench_scan() {
    let path = PathBuf::from(std::env::var("ROOMY_BENCH_PATH").expect("set ROOMY_BENCH_PATH"));
    let runs: usize = std::env::var("ROOMY_BENCH_RUNS").ok().and_then(|r| r.parse().ok()).unwrap_or(5);
    let mut times = Vec::new();
    for i in 0..runs {
        let heap0 = heap_in_use();
        let (u0, s0, _) = rusage();
        let t = Instant::now();
        let rx = spawn(path.clone(), Arc::default(), || {});
        let ScanResult::Done { root, .. } = rx.recv().unwrap() else { panic!("scan failed") };
        let wall = t.elapsed().as_secs_f64();
        let (u1, s1, rss) = rusage();
        let heap = heap_in_use().saturating_sub(heap0);
        let nodes = count(&root);
        println!(
            "run {i}: wall {:.3}s user {:.2}s sys {:.2}s nodes {nodes} files {} size {} tree_heap {:.1}MB ({:.1} B/node) peak_rss {:.1}MB node_size {}",
            wall, u1 - u0, s1 - s0, root.files, root.size,
            heap as f64 / 1e6, heap as f64 / nodes as f64, rss as f64 / 1e6, std::mem::size_of::<Node>()
        );
        times.push(wall);
        let t = Instant::now();
        let stats = crate::backend::analysis::stats::Stats::compute(&root);
        let stats_ms = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        let hits = crate::backend::analysis::search::search(&root, "e").len();
        println!("        stats {stats_ms:.0}ms ({} exts) search {:.0}ms ({hits} hits)", stats.extensions.len(), t.elapsed().as_secs_f64() * 1e3);
        let t = Instant::now();
        drop(root);
        println!("        drop {:.3}s", t.elapsed().as_secs_f64());
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!("min {:.3}s median {:.3}s", times[0], times[times.len() / 2]);
}
