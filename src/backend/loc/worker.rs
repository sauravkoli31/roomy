use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};

use super::{count_repo, pool, RepoStats};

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

/// Count `jobs` concurrently on the loc pool, submitted in the given order. Results arrive in any
/// order, followed by exactly one `Finished`. Sends nothing once `cancel` is set.
pub fn spawn(jobs: Vec<Job>, cancel: Arc<AtomicBool>, notify: impl Fn() + Send + 'static) -> mpsc::Receiver<LocMsg> {
    let (tx, rx) = mpsc::channel();
    let notify = Arc::new(Mutex::new(notify));
    let remaining = Arc::new(AtomicUsize::new(jobs.len()));
    let send = {
        let cancel = cancel.clone();
        move |tx: &mpsc::Sender<LocMsg>, msg: LocMsg| {
            if cancel.load(Ordering::Relaxed) || tx.send(msg).is_err() {
                return;
            }
            (notify.lock().unwrap_or_else(|e| e.into_inner()))();
        }
    };
    let send = Arc::new(send);
    if jobs.is_empty() {
        pool().spawn(move || send(&tx, LocMsg::Finished));
        return rx;
    }
    for job in jobs {
        let (tx, cancel, remaining, send) = (tx.clone(), cancel.clone(), remaining.clone(), send.clone());
        pool().spawn(move || {
            if !cancel.load(Ordering::Relaxed) {
                let result = count_repo(&job.dir, &job.nested, &cancel).map_err(|e| e.to_string());
                send(&tx, LocMsg::Counted { path: job.path, result });
            }
            // The last job to finish sends `Finished`, after its own result.
            if remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
                send(&tx, LocMsg::Finished);
            }
        });
    }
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

    #[test]
    fn every_job_is_counted_once_and_finished_comes_last() {
        let d = fixture("worker-many");
        write(&d, "a.rs", b"fn a() {}\n");
        let jobs: Vec<Job> = (0..12).map(|i| Job { path: vec![i], dir: d.clone(), nested: vec![] }).collect();

        let rx = spawn(jobs, Arc::new(AtomicBool::new(false)), || {});
        let msgs: Vec<_> = rx.iter().collect();
        assert_eq!(msgs.len(), 13);
        assert!(matches!(msgs.last(), Some(LocMsg::Finished)));
        let mut seen: Vec<usize> = msgs[..12]
            .iter()
            .map(|m| match m {
                LocMsg::Counted { path, result } => {
                    assert!(result.is_ok());
                    path[0]
                }
                LocMsg::Finished => panic!("Finished before every job was counted"),
            })
            .collect();
        seen.sort();
        assert_eq!(seen, (0..12).collect::<Vec<_>>());
    }
}
