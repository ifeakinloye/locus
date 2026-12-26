//! Bounded background screening queue: first in, first out, one job per paper.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::runtime::Handle;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore};
use tokio::task::AbortHandle;

use crate::AiError;
use crate::orchestrator::ScreeningOutput;

#[derive(Debug)]
pub enum QueueEvent<T> {
    Started {
        paper_id: String,
    },
    Finished {
        paper_id: String,
        output: T,
    },
    Cancelled {
        paper_id: String,
    },
    /// The job panicked.
    Crashed {
        paper_id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueSnapshot {
    pub paused: bool,
    pub max_concurrency: usize,
    /// Waiting, next first.
    pub queued: Vec<String>,
    /// Sorted by paper id.
    pub running: Vec<String>,
    pub finished: usize,
    pub cancelled: usize,
}

type Job<T> = Pin<Box<dyn Future<Output = T> + Send>>;

struct Running {
    /// Distinguishes this run from a later one for the same paper.
    run: u64,
    task: AbortHandle,
}

struct State<T> {
    paused: bool,
    queued: VecDeque<(String, Job<T>)>,
    running: HashMap<String, Running>,
    runs: u64,
    finished: usize,
    cancelled: usize,
}

struct Shared<T> {
    state: Mutex<State<T>>,
    wake: Notify,
    events: UnboundedSender<QueueEvent<T>>,
    runtime: Handle,
    max_concurrency: usize,
}

/// Dropping the queue cancels everything in it.
pub struct ScreeningQueue<T = Result<ScreeningOutput, AiError>> {
    shared: Arc<Shared<T>>,
    dispatcher: AbortHandle,
}

impl<T: Send + 'static> ScreeningQueue<T> {
    /// Must be called inside a Tokio runtime. The other methods may be called from any thread.
    pub fn new(max_concurrency: usize) -> (Self, UnboundedReceiver<QueueEvent<T>>) {
        let max_concurrency = max_concurrency.max(1);
        let (events, receiver) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                paused: false,
                queued: VecDeque::new(),
                running: HashMap::new(),
                runs: 0,
                finished: 0,
                cancelled: 0,
            }),
            wake: Notify::new(),
            events,
            runtime: Handle::current(),
            max_concurrency,
        });
        let dispatcher = shared
            .runtime
            .spawn(dispatch(Arc::clone(&shared)))
            .abort_handle();
        (Self { shared, dispatcher }, receiver)
    }

    /// Returns `false` and drops `job` if the paper is already queued or running.
    pub fn enqueue<F>(&self, paper_id: impl Into<String>, job: F) -> bool
    where
        F: Future<Output = T> + Send + 'static,
    {
        let paper_id = paper_id.into();
        {
            let mut state = self.shared.state();
            if state.running.contains_key(&paper_id)
                || state.queued.iter().any(|(id, _)| *id == paper_id)
            {
                return false;
            }
            state.queued.push_back((paper_id, Box::pin(job)));
        }
        self.shared.wake.notify_one();
        true
    }

    /// Stop starting jobs. Running jobs carry on.
    pub fn pause(&self) {
        self.shared.state().paused = true;
    }

    pub fn resume(&self) {
        self.shared.state().paused = false;
        self.shared.wake.notify_one();
    }

    /// Returns `false` if the paper is neither queued nor running.
    pub fn cancel_paper(&self, paper_id: &str) -> bool {
        let mut dropped = None;
        let mut aborted = None;
        {
            let mut state = self.shared.state();
            if let Some(at) = state.queued.iter().position(|(id, _)| id == paper_id) {
                dropped = state.queued.remove(at);
            } else {
                aborted = state.running.remove(paper_id);
            }
            if dropped.is_none() && aborted.is_none() {
                return false;
            }
            state.cancelled += 1;
            self.shared.send(QueueEvent::Cancelled {
                paper_id: paper_id.to_string(),
            });
        }
        if let Some(running) = aborted {
            running.task.abort();
        }
        true
    }

    /// Returns how many jobs were cancelled.
    pub fn cancel_all(&self) -> usize {
        let (queued, running) = {
            let mut state = self.shared.state();
            let queued = std::mem::take(&mut state.queued);
            let running = std::mem::take(&mut state.running);
            state.cancelled += queued.len() + running.len();
            for paper_id in running.keys().chain(queued.iter().map(|(id, _)| id)) {
                self.shared.send(QueueEvent::Cancelled {
                    paper_id: paper_id.clone(),
                });
            }
            (queued, running)
        };
        for job in running.values() {
            job.task.abort();
        }
        queued.len() + running.len()
    }

    pub fn snapshot(&self) -> QueueSnapshot {
        let state = self.shared.state();
        let mut running: Vec<String> = state.running.keys().cloned().collect();
        running.sort();
        QueueSnapshot {
            paused: state.paused,
            max_concurrency: self.shared.max_concurrency,
            queued: state.queued.iter().map(|(id, _)| id.clone()).collect(),
            running,
            finished: state.finished,
            cancelled: state.cancelled,
        }
    }
}

impl<T> Drop for ScreeningQueue<T> {
    fn drop(&mut self) {
        self.dispatcher.abort();
        let (queued, running) = {
            let mut state = self.shared.state();
            (
                std::mem::take(&mut state.queued),
                std::mem::take(&mut state.running),
            )
        };
        drop(queued);
        for job in running.values() {
            job.task.abort();
        }
    }
}

impl<T> Shared<T> {
    fn state(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().expect("queue lock poisoned")
    }

    fn send(&self, event: QueueEvent<T>) {
        let _ = self.events.send(event);
    }
}

async fn dispatch<T: Send + 'static>(shared: Arc<Shared<T>>) {
    let slots = Arc::new(Semaphore::new(shared.max_concurrency));
    while let Ok(mut slot) = Arc::clone(&slots).acquire_owned().await {
        while let Err(unused) = start_next(&shared, slot) {
            slot = unused;
            shared.wake.notified().await;
        }
    }
}

/// Start the oldest job in `slot`, or hand the slot back if nothing may start.
fn start_next<T: Send + 'static>(
    shared: &Arc<Shared<T>>,
    slot: OwnedSemaphorePermit,
) -> Result<(), OwnedSemaphorePermit> {
    let mut state = shared.state();
    if state.paused {
        return Err(slot);
    }
    let Some((paper_id, job)) = state.queued.pop_front() else {
        return Err(slot);
    };
    state.runs += 1;
    let run = state.runs;
    shared.send(QueueEvent::Started {
        paper_id: paper_id.clone(),
    });
    let ticket = Ticket {
        shared: Arc::clone(shared),
        paper_id: paper_id.clone(),
        run,
    };
    let task = shared
        .runtime
        .spawn(async move {
            let _slot = slot;
            let output = job.await;
            ticket.finish(output);
        })
        .abort_handle();
    state.running.insert(paper_id, Running { run, task });
    Ok(())
}

/// Held by a running job. If it drops while still registered, the job panicked.
struct Ticket<T> {
    shared: Arc<Shared<T>>,
    paper_id: String,
    run: u64,
}

impl<T> Ticket<T> {
    fn release(&self, state: &mut State<T>) -> bool {
        let current = state
            .running
            .get(&self.paper_id)
            .is_some_and(|r| r.run == self.run);
        if current {
            state.running.remove(&self.paper_id);
        }
        current
    }

    fn finish(self, output: T) {
        let mut state = self.shared.state();
        if self.release(&mut state) {
            state.finished += 1;
            self.shared.send(QueueEvent::Finished {
                paper_id: self.paper_id.clone(),
                output,
            });
        }
    }
}

impl<T> Drop for Ticket<T> {
    fn drop(&mut self) {
        let mut state = self.shared.state();
        if self.release(&mut state) {
            self.shared.send(QueueEvent::Crashed {
                paper_id: self.paper_id.clone(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use tokio::sync::oneshot;

    use super::*;

    async fn next<T>(events: &mut UnboundedReceiver<QueueEvent<T>>) -> QueueEvent<T> {
        tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("timed out waiting for a queue event")
            .expect("queue closed")
    }

    fn label<T>(event: &QueueEvent<T>) -> (&'static str, String) {
        match event {
            QueueEvent::Started { paper_id } => ("started", paper_id.clone()),
            QueueEvent::Finished { paper_id, .. } => ("finished", paper_id.clone()),
            QueueEvent::Cancelled { paper_id } => ("cancelled", paper_id.clone()),
            QueueEvent::Crashed { paper_id } => ("crashed", paper_id.clone()),
        }
    }

    async fn settle() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    async fn gated(gate: oneshot::Receiver<()>) {
        let _ = gate.await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn never_runs_more_than_the_limit() {
        let (queue, mut events) = ScreeningQueue::<()>::new(2);
        let live = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        for i in 0..6 {
            let live = Arc::clone(&live);
            let peak = Arc::clone(&peak);
            assert!(queue.enqueue(format!("p{i}"), async move {
                peak.fetch_max(live.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(20)).await;
                live.fetch_sub(1, Ordering::SeqCst);
            }));
        }
        let mut finished = 0;
        while finished < 6 {
            if matches!(next(&mut events).await, QueueEvent::Finished { .. }) {
                finished += 1;
            }
        }
        assert_eq!(peak.load(Ordering::SeqCst), 2);
        assert_eq!(queue.snapshot().finished, 6);
    }

    #[tokio::test]
    async fn pause_holds_jobs_and_resume_runs_them_in_order() {
        let (queue, mut events) = ScreeningQueue::<()>::new(1);
        queue.pause();
        assert!(queue.enqueue("a", async {}));
        assert!(queue.enqueue("b", async {}));
        assert!(!queue.enqueue("a", async {}));
        settle().await;
        assert!(events.try_recv().is_err());
        let snapshot = queue.snapshot();
        assert!(snapshot.paused);
        assert_eq!(snapshot.queued, ["a", "b"]);

        queue.resume();
        let mut seen = Vec::new();
        for _ in 0..4 {
            seen.push(label(&next(&mut events).await));
        }
        let expected = [
            ("started", "a"),
            ("finished", "a"),
            ("started", "b"),
            ("finished", "b"),
        ]
        .map(|(kind, id)| (kind, id.to_string()));
        assert_eq!(seen, expected);
    }

    #[tokio::test]
    async fn cancelling_a_running_job_stops_it_and_frees_the_slot() {
        let (queue, mut events) = ScreeningQueue::<()>::new(1);
        let (mut keep_a, gate_a) = oneshot::channel();
        let (_keep_c, gate_c) = oneshot::channel();
        queue.enqueue("a", gated(gate_a));
        queue.enqueue("b", async {});
        queue.enqueue("c", gated(gate_c));
        assert_eq!(label(&next(&mut events).await), ("started", "a".into()));

        assert!(queue.cancel_paper("b"));
        assert!(queue.cancel_paper("a"));
        assert!(!queue.cancel_paper("a"));
        tokio::time::timeout(Duration::from_secs(5), keep_a.closed())
            .await
            .expect("cancelled job was not dropped");

        assert_eq!(label(&next(&mut events).await), ("cancelled", "b".into()));
        assert_eq!(label(&next(&mut events).await), ("cancelled", "a".into()));
        assert_eq!(label(&next(&mut events).await), ("started", "c".into()));
        assert_eq!(queue.snapshot().running, ["c"]);
    }

    #[tokio::test]
    async fn cancel_all_empties_the_queue() {
        let (queue, mut events) = ScreeningQueue::<()>::new(1);
        let (_keep, gate) = oneshot::channel();
        queue.enqueue("a", gated(gate));
        queue.enqueue("b", async {});
        assert_eq!(label(&next(&mut events).await), ("started", "a".into()));

        assert_eq!(queue.cancel_all(), 2);
        let snapshot = queue.snapshot();
        assert!(snapshot.queued.is_empty() && snapshot.running.is_empty());
        assert_eq!(snapshot.cancelled, 2);
        settle().await;
        let rest: Vec<_> = std::iter::from_fn(|| events.try_recv().ok())
            .map(|e| label(&e).0)
            .collect();
        assert_eq!(rest, ["cancelled", "cancelled"]);
    }

    #[tokio::test]
    async fn a_panicking_job_is_reported_and_the_queue_continues() {
        let (queue, mut events) = ScreeningQueue::<()>::new(1);
        queue.enqueue("bad", async { panic!("job failed") });
        queue.enqueue("good", async {});
        let mut seen = Vec::new();
        for _ in 0..4 {
            seen.push(label(&next(&mut events).await).0);
        }
        assert_eq!(seen, ["started", "crashed", "started", "finished"]);
    }
}
