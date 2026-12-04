use crate::{
    queue::Queue,
    retired_list::RetiredList,
    scope::Scope,
    task_batch::{TaskBatch, Waiter},
    worker::spawn_worker,
};
use std::{
    mem::DropGuard,
    num::NonZeroUsize,
    sync::Arc,
    thread::{self, JoinHandle},
};

/// A high-performance thread pool with lock-free task dispatch.
///
/// `ZeroPool` coordinates tasks across worker threads using a single lock-free
/// FIFO queue and cooperative memory reclamation. Tasks write their results
/// directly to caller-provided memory via function pointers without virtual dispatch.
pub struct ZeroPool {
    pub(crate) queue: Arc<Queue>,
    pub(crate) workers: Box<[JoinHandle<RetiredList>]>,
}

impl ZeroPool {
    /// Creates a new thread pool with worker count equal to available parallelism.
    ///
    /// Worker count is determined by `std::thread::available_parallelism()`,
    /// falling back to 1 if unavailable. This is usually the optimal choice
    /// for CPU-bound workloads.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use zero_pool::ZeroPool;
    /// let pool = ZeroPool::new();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        let worker_count = thread::available_parallelism().unwrap_or(NonZeroUsize::MIN);
        Self::with_workers(worker_count)
    }

    /// Creates a new thread pool with the specified number of workers.
    ///
    /// Use this when you need precise control over the worker count,
    /// for example when coordinating with other thread pools or
    /// when you know the optimal count for your specific workload.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use std::num::NonZeroUsize;
    /// use zero_pool::ZeroPool;
    /// let pool = ZeroPool::with_workers(NonZeroUsize::new(4).unwrap());
    /// ```
    #[must_use]
    pub fn with_workers(worker_count: NonZeroUsize) -> Self {
        let worker_count = worker_count.get();
        let queue = Arc::new(Queue::new(worker_count));

        let workers = (0..worker_count)
            .map(|id| spawn_worker(id, queue.clone()))
            .collect();

        ZeroPool { queue, workers }
    }

    /// Creates a scope for executing concurrent tasks that can borrow from the stack.
    ///
    /// All tasks are guaranteed to complete before `scope` returns.
    /// If any task panics, the panic is propagated to the caller once all tasks complete.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use zero_pool::ZeroPool;
    ///
    /// struct Params { value: u64, result: u64 }
    /// fn compute(p: &mut Params) { p.result = p.value * 2; }
    ///
    /// let pool = ZeroPool::new();
    /// let mut p1 = [Params { value: 10, result: 0 }];
    /// let mut p2 = [Params { value: 20, result: 0 }];
    ///
    /// pool.scope(|s| {
    ///     s.run(compute, &mut p1);
    ///     s.run(compute, &mut p2);
    /// });
    ///
    /// assert_eq!(p1[0].result, 20);
    /// assert_eq!(p2[0].result, 40);
    /// ```
    pub fn scope<'env, F, R>(&'env self, f: F) -> R
    where
        F: for<'scope> FnOnce(&'scope Scope<'scope, 'env>) -> R,
    {
        let scope = Scope::new(self);
        let _guard = DropGuard::new(&scope, Scope::wait);
        f(&scope)
    }

    /// Submits tasks and waits for all to complete.
    ///
    /// If any task panics, the panic is propagated to the caller once all tasks complete.
    /// Zero-sized parameter types (`size_of::<T>() == 0`) are rejected at compile time.
    ///
    /// ```rust
    /// use zero_pool::ZeroPool;
    ///
    /// struct Params { value: u64, result: u64 }
    /// fn compute(p: &mut Params) { p.result = p.value * 2; }
    ///
    /// let pool = ZeroPool::new();
    /// let mut params = [Params { value: 42, result: 0 }];
    /// pool.run(compute, &mut params);
    /// assert_eq!(params[0].result, 84);
    /// ```
    ///
    /// ```compile_fail
    /// use zero_pool::ZeroPool;
    /// let pool = ZeroPool::new();
    /// pool.run(|_: &mut ()| {}, &mut [(), ()]);
    /// ```
    pub fn run<T: Send>(&self, task_fn: fn(&mut T), params: &mut [T]) {
        if !params.is_empty() {
            let waiter = Waiter::new(params.len());
            let batch = unsafe {
                TaskBatch::new(
                    task_fn,
                    params,
                    Some((&raw const waiter, thread::current())),
                )
            };
            self.queue.enqueue(batch, params.len(), &self.workers);
            waiter.wait();
        }
    }

    /// Submits tasks without waiting for completion.
    ///
    /// # Safety
    ///
    /// The caller must ensure that `params` is valid for mutable access and remains
    /// alive without aliasing until all tasks finish.
    pub unsafe fn run_detached<T: Send>(&self, task_fn: fn(&mut T), params: *mut [T]) {
        if !params.is_empty() {
            let batch = unsafe { TaskBatch::new(task_fn, params, None) };
            self.queue.enqueue(batch, params.len(), &self.workers);
        }
    }
}

impl Default for ZeroPool {
    /// Creates a new thread pool with default settings
    ///
    /// Equivalent to calling `ZeroPool::new()`. Worker count is determined by
    /// `std::thread::available_parallelism()`, falling back to 1 if unavailable.
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ZeroPool {
    fn drop(&mut self) {
        self.queue.shutdown(&self.workers);

        // Hold all workers' retired lists until every worker has exited so no
        // worker drops a batch that another worker is still referencing.
        let _retired: Vec<_> = std::mem::take(&mut self.workers)
            .into_vec()
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect();
    }
}
