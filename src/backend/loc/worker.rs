use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

use super::{count_repo, RepoStats};

pub struct Job {
    pub path: Vec<usize>,
    pub dir: PathBuf,
    pub nested: Vec<PathBuf>,
}

pub enum LocMsg {
    Counted { path: Vec<usize>, result: Result<RepoStats, String> },
    Finished,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LocResult {
    Pending,
    Counted(RepoStats),
    Failed(String),
}

/// Count `jobs` in order on a background thread. Sends nothing once `cancel` is set.
pub fn spawn(jobs: Vec<Job>, cancel: Arc<AtomicBool>, notify: impl Fn() + Send + 'static) -> mpsc::Receiver<LocMsg> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("loc-coordinator".into())
        .spawn(move || {
            for job in jobs {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let result = count_repo(&job.dir, &job.nested, &cancel).map_err(|e| e.to_string());
                if cancel.load(Ordering::Relaxed) || tx.send(LocMsg::Counted { path: job.path, result }).is_err() {
                    return;
                }
                notify();
            }
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(LocMsg::Finished);
                notify();
            }
        })
        .expect("spawn loc coordinator");
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::backend::loc::tests::{fixture, write};

    #[test]
    fn worker_streams_results_and_respects_cancel() {
        let d = fixture("worker");
        write(&d, "a.rs", b"fn a() {}\n");
        let job = || Job { path: vec![], dir: d.clone(), nested: vec![] };

        let rx = spawn(vec![job()], Arc::new(AtomicBool::new(false)), || {});
        let msgs: Vec<_> = rx.iter().collect();
        assert!(matches!(&msgs[0], LocMsg::Counted { result: Ok(s), .. } if s.total.code == 1));
        assert!(matches!(msgs[1], LocMsg::Finished));

        let rx = spawn(vec![job()], Arc::new(AtomicBool::new(true)), || {});
        assert_eq!(rx.iter().count(), 0, "a cancelled worker sends nothing");
    }
}
