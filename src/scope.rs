use crate::TaskFnPointer;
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
    pub fn run<T: Sync + 'scope>(&self, task_fn: fn(&T), params: &'scope [T]) {
        let fn_ptr = unsafe { std::mem::transmute::<fn(&T), TaskFnPointer>(task_fn) };
        unsafe { self.run_raw(fn_ptr, std::ptr::from_ref(params).cast_mut()) };
    }

    /// Submits mutable tasks to the pool within this scope.
    pub fn run_mut<T: Send + 'scope>(&self, task_fn: fn(&mut T), params: &'scope mut [T]) {
        let fn_ptr = unsafe { std::mem::transmute::<fn(&mut T), TaskFnPointer>(task_fn) };
        unsafe { self.run_raw(fn_ptr, params) };
    }

    unsafe fn run_raw<T>(&self, fn_ptr: TaskFnPointer, params: *mut [T]) {
        if !params.is_empty() {
            let len = params.len();
            self.waiter.counter.fetch_add(len, Ordering::Relaxed);
            let waiter = Some((&raw const self.waiter, self.thread.clone()));
            let batch = unsafe { TaskBatch::new(fn_ptr, params, waiter) };
            self.pool.queue.enqueue(batch, len, &self.pool.workers);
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
