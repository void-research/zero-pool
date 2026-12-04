use crate::pool::ZeroPool;
use crate::task_batch::{TaskBatch, Waiter};
use std::marker::PhantomData;
use std::sync::atomic::Ordering;
use std::thread::{self, Thread};

/// A scope for spawning concurrent tasks that borrow from the local stack.
///
/// All submitted tasks are guaranteed to complete before the scope exits.
pub struct Scope<'scope, 'env: 'scope> {
    waiter: Waiter,
    pool: &'env ZeroPool,
    thread: Thread,
    _marker: PhantomData<(&'scope mut &'scope (), &'env mut &'env ())>,
}

impl<'scope, 'env> Scope<'scope, 'env> {
    #[inline]
    pub(crate) fn new(pool: &'env ZeroPool) -> Self {
        Self {
            waiter: Waiter::new(0),
            pool,
            thread: thread::current(),
            _marker: PhantomData,
        }
    }

    /// Submits tasks to the pool within this scope.
    pub fn run<T: Send + 'scope>(&self, task_fn: fn(&mut T), params: &'scope mut [T]) {
        if !params.is_empty() {
            self.waiter
                .counter
                .fetch_add(params.len(), Ordering::Relaxed);
            let batch = unsafe {
                TaskBatch::new(
                    task_fn,
                    params,
                    Some((&raw const self.waiter, self.thread.clone())),
                )
            };
            self.pool
                .queue
                .enqueue(batch, params.len(), &self.pool.workers);
        }
    }

    /// Waits for all tasks currently submitted to this scope to complete.
    ///
    /// Can be called multiple times to synchronize between phases of work.
    /// If any task panicked, resumes unwinding that panic once all tasks finish.
    #[inline]
    pub fn wait(&self) {
        self.waiter.wait();
    }

    /// Checks if all submitted tasks have finished.
    #[must_use]
    #[inline]
    pub fn is_complete(&self) -> bool {
        self.waiter.counter.load(Ordering::Acquire) == 0
    }
}
