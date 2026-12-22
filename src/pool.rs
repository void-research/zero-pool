use crate::{
    TaskFnPointer,
    queue::Queue,
    retired_list::RetiredList,
    scope::Scope,
    task_batch::{TaskBatch, Waiter},
    worker::worker_loop,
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
    /// # Panics
    ///
    /// Panics if spawning a worker thread fails.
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
            .map(|id| {
                let queue = queue.clone();
                thread::Builder::new()
                    .name(format!("zp{id}"))
                    .spawn(move || {
                        worker_loop(&queue, &queue.local_epochs[id], &queue.worker_states[id])
                    })
                    .expect("spawn failed")
            })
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
    ///     s.run_mut(compute, &mut p1);
    ///     s.run_mut(compute, &mut p2);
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
    ///
    /// ```rust
    /// use std::sync::atomic::{AtomicU64, Ordering};
    /// use zero_pool::ZeroPool;
    ///
    /// struct Params<'a> { value: u64, sum: &'a AtomicU64 }
    /// fn accumulate(p: &Params<'_>) { p.sum.fetch_add(p.value, Ordering::Relaxed); }
    ///
    /// let pool = ZeroPool::new();
    /// let sum = AtomicU64::new(0);
    /// let params = [Params { value: 20, sum: &sum }, Params { value: 22, sum: &sum }];
    /// pool.run(accumulate, &params);
    /// assert_eq!(sum.load(Ordering::Relaxed), 42);
    /// ```
    pub fn run<T: Sync>(&self, task_fn: fn(&T), params: &[T]) {
        match params {
            [] => {}
            [single] if !thread::panicking() => task_fn(single),
            _ => {
                let fn_ptr = unsafe { std::mem::transmute::<fn(&T), TaskFnPointer>(task_fn) };
                unsafe { self.run_raw(fn_ptr, std::ptr::from_ref(params).cast_mut()) };
            }
        }
    }

    /// Submits mutable tasks and waits for all to complete.
    ///
    /// Each task receives exclusive mutable access to its own element in `params`.
    /// If any task panics, the panic is propagated to the caller once all tasks complete.
    ///
    /// ```rust
    /// use zero_pool::ZeroPool;
    ///
    /// struct Params { value: u64, result: u64 }
    /// fn compute(p: &mut Params) { p.result = p.value * 2; }
    ///
    /// let pool = ZeroPool::new();
    /// let mut params = [Params { value: 42, result: 0 }];
    /// pool.run_mut(compute, &mut params);
    /// assert_eq!(params[0].result, 84);
    /// ```
    pub fn run_mut<T: Send>(&self, task_fn: fn(&mut T), params: &mut [T]) {
        match params {
            [] => {}
            [single] if !thread::panicking() => task_fn(single),
            _ => {
                let fn_ptr = unsafe { std::mem::transmute::<fn(&mut T), TaskFnPointer>(task_fn) };
                unsafe { self.run_raw(fn_ptr, params) };
            }
        }
    }

    /// Submits tasks without waiting for completion.
    ///
    /// # Safety
    ///
    /// The caller must ensure that `params` remains valid for shared reads until all
    /// tasks finish.
    pub unsafe fn run_detached<T: Sync>(&self, task_fn: fn(&T), params: *const [T]) {
        let fn_ptr = unsafe { std::mem::transmute::<fn(&T), TaskFnPointer>(task_fn) };
        unsafe { self.run_detached_raw(fn_ptr, params.cast_mut()) };
    }

    /// Submits mutable tasks without waiting for completion.
    ///
    /// # Safety
    ///
    /// The caller must ensure that `params` is valid for mutable access and remains
    /// alive without aliasing until all tasks finish.
    pub unsafe fn run_detached_mut<T: Send>(&self, task_fn: fn(&mut T), params: *mut [T]) {
        let fn_ptr = unsafe { std::mem::transmute::<fn(&mut T), TaskFnPointer>(task_fn) };
        unsafe { self.run_detached_raw(fn_ptr, params) };
    }

    unsafe fn run_raw<T>(&self, fn_ptr: TaskFnPointer, params: *mut [T]) {
        let waiter = Waiter::new(params.len());
        let batch =
            unsafe { TaskBatch::new(fn_ptr, params, Some((&raw const waiter, thread::current()))) };
        self.queue.enqueue(batch, params.len(), &self.workers);
        waiter.wait();
    }

    unsafe fn run_detached_raw<T>(&self, fn_ptr: TaskFnPointer, params: *mut [T]) {
        if !params.is_empty() {
            let batch = unsafe { TaskBatch::new(fn_ptr, params, None) };
            self.queue.enqueue(batch, params.len(), &self.workers);
        }
    }
}

impl Default for ZeroPool {
    /// Creates a new thread pool with default settings.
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
            .into_iter()
            .filter_map(|handle| handle.join().ok())
            .collect();
    }
}
