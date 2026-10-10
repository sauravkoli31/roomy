//! Background threads for the per-folder analyses (search, folder stats). At most one thread
//! runs per kind: a request made while one runs waits for it, and only the newest waiting request
//! is kept. Results of superseded requests are dropped.

use std::sync::mpsc;
use std::thread;

use eframe::egui;

type Task<T> = Box<dyn FnOnce() -> T + Send>;

struct Running<K, T> {
    generation: u64,
    key: K,
    rx: mpsc::Receiver<T>,
}

pub struct Jobs<K, T> {
    ctx: egui::Context,
    /// Bumped by every request and by `clear`; only a result started under the current value is kept.
    generation: u64,
    /// Key of the newest request whose result has not arrived yet.
    latest: Option<K>,
    running: Option<Running<K, T>>,
    /// The newest request, waiting for the running thread to finish.
    queued: Option<(K, Task<T>)>,
}

impl<K: Clone + PartialEq + Send + 'static, T: Send + 'static> Jobs<K, T> {
    pub fn new(ctx: egui::Context) -> Self {
        Self { ctx, generation: 0, latest: None, running: None, queued: None }
    }

    /// Whether `key` is the newest request. Stays true if its thread died, so a failing job is
    /// not restarted every frame.
    pub fn requested(&self, key: &K) -> bool {
        self.latest.as_ref() == Some(key)
    }

    /// Whether the newest request is still being computed.
    pub fn pending(&self) -> bool {
        self.queued.is_some() || self.running.as_ref().is_some_and(|r| r.generation == self.generation)
    }

    /// Compute `task` in the background, superseding any earlier request.
    pub fn request(&mut self, key: K, task: impl FnOnce() -> T + Send + 'static) {
        self.generation += 1;
        self.latest = Some(key.clone());
        if self.running.is_some() {
            self.queued = Some((key, Box::new(task)));
        } else {
            self.spawn(key, Box::new(task));
        }
    }

    /// Drop every request; a thread already running finishes and its result is discarded.
    pub fn clear(&mut self) {
        if self.latest.is_some() || self.queued.is_some() {
            self.generation += 1;
            self.latest = None;
            self.queued = None;
        }
    }

    /// The result of the newest request, once it has arrived.
    pub fn poll(&mut self) -> Option<(K, T)> {
        let result = match self.running.as_ref()?.rx.try_recv() {
            Ok(value) => Some(value),
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => None, // the task panicked
        };
        let done = self.running.take()?;
        if let Some((key, task)) = self.queued.take() {
            self.spawn(key, task);
        }
        let value = result.filter(|_| done.generation == self.generation)?;
        self.latest = None;
        Some((done.key, value))
    }

    fn spawn(&mut self, key: K, task: Task<T>) {
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(task());
            ctx.request_repaint();
        });
        self.running = Some(Running { generation: self.generation, key, rx });
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn wait<K: Clone + PartialEq + Send + 'static, T: Send + 'static>(jobs: &mut Jobs<K, T>) -> Option<(K, T)> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if let Some(r) = jobs.poll() {
                return Some(r);
            }
            if !jobs.pending() && jobs.running.is_none() {
                return None;
            }
            thread::sleep(Duration::from_millis(1));
        }
        None
    }

    #[test]
    fn newer_request_supersedes_running_one() {
        let mut jobs = Jobs::new(egui::Context::default());
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        jobs.request("a", move || {
            gate_rx.recv().ok();
            1
        });
        jobs.request("b", || 2);
        jobs.request("c", || 3);
        assert!(jobs.pending() && jobs.requested(&"c") && !jobs.requested(&"b"));
        gate_tx.send(()).unwrap();
        assert_eq!(wait(&mut jobs), Some(("c", 3)), "only the newest request is delivered");
        assert!(!jobs.pending() && !jobs.requested(&"c"));
    }

    #[test]
    fn clear_drops_running_result() {
        let mut jobs = Jobs::new(egui::Context::default());
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        jobs.request("a", move || {
            gate_rx.recv().ok();
            1
        });
        jobs.clear();
        assert!(!jobs.pending() && !jobs.requested(&"a"));
        gate_tx.send(()).unwrap();
        assert_eq!(wait(&mut jobs), None);
        assert!(jobs.running.is_none());
    }

    #[test]
    fn panicking_task_ends_pending_without_restart() {
        let mut jobs: Jobs<&str, i32> = Jobs::new(egui::Context::default());
        jobs.request("a", || panic!("boom"));
        assert_eq!(wait(&mut jobs), None);
        assert!(!jobs.pending());
        assert!(jobs.requested(&"a"), "a failed request must not be retried");
    }
}
