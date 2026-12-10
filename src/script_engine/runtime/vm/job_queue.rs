//! Boa Promise job scheduling and JavaScript CPU budget accounting.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::poll_fn;
use std::time::{Duration, Instant};

use boa_engine::Context;
use boa_engine::job::{FutureJob, JobQueue, NativeJob};
use futures::{StreamExt, stream::FuturesUnordered};

/// Non-blocking `JobQueue` driving Boa Promises on a `tokio::task::LocalSet` while
/// tracking pure JS CPU execution time separately from awaited network IO.
pub(crate) struct TokioJobQueue {
    /// Queued synchronous microtasks / promise reactions.
    jobs: RefCell<VecDeque<NativeJob>>,
    /// Host work polled by the invocation itself, never detached from its lifetime.
    futures: RefCell<FuturesUnordered<FutureJob>>,
    /// Accumulated JS CPU time.
    pub(super) cpu_elapsed: Cell<Duration>,
    /// CPU time budget.
    pub(super) cpu_limit: Cell<Duration>,
    /// Flag set if CPU budget was exceeded.
    pub(super) cpu_timed_out: Cell<bool>,
}

impl TokioJobQueue {
    /// Creates a new `TokioJobQueue` with the given CPU execution budget.
    pub(super) fn new(cpu_limit: Duration) -> Self {
        Self {
            jobs: RefCell::new(VecDeque::new()),
            futures: RefCell::new(FuturesUnordered::new()),
            cpu_elapsed: Cell::new(Duration::ZERO),
            cpu_limit: Cell::new(cpu_limit),
            cpu_timed_out: Cell::new(false),
        }
    }

    /// Resets the budget and discards any jobs left over from the previous unit.
    pub(super) fn reset(&self, cpu_limit: Duration) {
        self.jobs.borrow_mut().clear();
        self.futures.borrow_mut().clear();
        self.cpu_elapsed.set(Duration::ZERO);
        self.cpu_limit.set(cpu_limit);
        self.cpu_timed_out.set(false);
    }

    /// Only idle queues may be returned to the warm VM pool.
    pub(super) fn is_idle(&self) -> bool {
        self.jobs.borrow().is_empty() && self.futures.borrow().is_empty()
    }

    /// Adds synchronous CPU elapsed time and checks whether the budget was exceeded.
    pub(super) fn record_cpu(&self, delta: Duration) -> bool {
        let total = self.cpu_elapsed.get().saturating_add(delta);
        self.cpu_elapsed.set(total);
        if total > self.cpu_limit.get() {
            self.cpu_timed_out.set(true);
            true
        } else {
            false
        }
    }
}

impl JobQueue for TokioJobQueue {
    fn enqueue_promise_job(&self, job: NativeJob, _: &mut Context) {
        self.jobs.borrow_mut().push_back(job);
    }

    fn run_jobs(&self, context: &mut Context) {
        loop {
            let next = self.jobs.borrow_mut().pop_front();
            let Some(job) = next else {
                break;
            };
            let t0 = Instant::now();
            let res = job.call(context);
            if self.record_cpu(t0.elapsed()) || res.is_err() {
                self.jobs.borrow_mut().clear();
                return;
            }
        }
    }

    fn enqueue_future_job(&self, future: FutureJob, _: &mut Context) {
        self.futures.borrow().push(future);
    }

    fn run_jobs_async<'a, 'ctx, 'fut>(
        &'a self,
        context: &'ctx mut Context,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'fut>>
    where
        'a: 'fut,
        'ctx: 'fut,
    {
        Box::pin(async move {
            loop {
                self.run_jobs(context);
                if self.cpu_timed_out.get() {
                    break;
                }
                // The RefCell borrow ends at each poll, before running the next JS job.
                let next = poll_fn(|cx| self.futures.borrow_mut().poll_next_unpin(cx)).await;
                let Some(job) = next else {
                    break;
                };
                self.jobs.borrow_mut().push_back(job);
            }
        })
    }
}
