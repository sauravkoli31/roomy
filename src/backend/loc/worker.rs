use std::io;
use std::panic::{catch_unwind, AssertUnwindSafe};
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
    spawn_with(jobs, cancel, notify, |job, cancel| count_repo(&job.dir, &job.nested, cancel))
}

fn spawn_with(
    jobs: Vec<Job>,
    cancel: Arc<AtomicBool>,
    notify: impl Fn() + Send + 'static,
    count: impl Fn(&Job, &AtomicBool) -> io::Result<RepoStats> + Send + Sync + 'static,
) -> mpsc::Receiver<LocMsg> {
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
    let count = Arc::new(count);
    if jobs.is_empty() {
        pool().spawn(move || send(&tx, LocMsg::Finished));
        return rx;
    }
    for job in jobs {
        let (tx, cancel, remaining, send, count) = (tx.clone(), cancel.clone(), remaining.clone(), send.clone(), count.clone());
        pool().spawn(move || {
            if !cancel.load(Ordering::Relaxed) {
                // A panic in one repo must fail that repo only: an escaped panic aborts the process.
                let result = match catch_unwind(AssertUnwindSafe(|| count(&job, &cancel))) {
                    Ok(result) => result.map_err(|e| e.to_string()),
                    Err(_) => Err("counting failed".into()),
                };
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
    fn a_panicking_job_fails_only_its_repo() {
        let jobs: Vec<Job> = (0..6).map(|i| Job { path: vec![i], dir: PathBuf::new(), nested: vec![] }).collect();
        let count = |job: &Job, _: &AtomicBool| {
            if job.path[0] == 2 {
                panic!("boom");
            }
            Ok(RepoStats::default())
        };

        let rx = spawn_with(jobs, Arc::new(AtomicBool::new(false)), || {}, count);
        let msgs: Vec<_> = rx.iter().collect();
        assert_eq!(msgs.len(), 7);
        assert!(matches!(msgs.last(), Some(LocMsg::Finished)));
        for m in &msgs[..6] {
            match m {
                LocMsg::Counted { path, result } if path[0] == 2 => assert_eq!(result.as_ref().unwrap_err(), "counting failed"),
                LocMsg::Counted { result, .. } => assert!(result.is_ok()),
                LocMsg::Finished => panic!("Finished before every job was counted"),
            }
        }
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
