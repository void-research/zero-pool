use crate::pool::ZeroPool;
use crate::task_batch::{ScopeWaiter, TaskBatch};
use std::marker::PhantomData;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use std::thread::{self, Thread};

/// A scope for spawning concurrent tasks that borrow from the local stack.
///
/// All submitted tasks are guaranteed to complete before the scope exits.
pub struct Scope<'scope, 'env: 'scope> {
    waiter: ScopeWaiter,
    pool: &'env ZeroPool,
    thread: Thread,
    _marker: PhantomData<(&'scope mut &'scope (), &'env mut &'env ())>,
}

impl<'scope, 'env> Scope<'scope, 'env> {
    pub(crate) fn new(pool: &'env ZeroPool) -> Self {
        Self {
            waiter: ScopeWaiter {
                counter: AtomicUsize::new(0),
                panic: AtomicPtr::new(std::ptr::null_mut()),
            },
            pool,
            thread: thread::current(),
            _marker: PhantomData,
        }
    }

    /// Submits tasks to the pool within this scope.
    #[inline]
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
            self.pool.enqueue(batch, params.len());
        }
    }

    /// Waits for all tasks currently submitted to this scope to complete.
    ///
    /// Can be called multiple times to synchronize between phases of work.
    /// If any task panicked, resumes unwinding that panic once all tasks finish.
    #[inline]
    pub fn wait(&self) {
        while self.waiter.counter.load(Ordering::Acquire) != 0 {
            thread::park();
        }

        if !self.waiter.panic.load(Ordering::Relaxed).is_null() {
            self.rethrow_panic();
        }
    }

    #[cold]
    #[inline(never)]
    fn rethrow_panic(&self) {
        let panic_ptr = self
            .waiter
            .panic
            .swap(std::ptr::null_mut(), Ordering::Acquire);
        if !panic_ptr.is_null() {
            let payload = unsafe { Box::from_raw(panic_ptr) };
            if !thread::panicking() {
                std::panic::resume_unwind(*payload);
            }
        }
    }

    /// Checks if all submitted tasks have finished.
    #[must_use]
    #[inline]
    pub fn is_complete(&self) -> bool {
        self.waiter.counter.load(Ordering::Acquire) == 0
    }
}

/// Guard ensuring all scoped tasks complete even if unwinding due to a panic.
pub(crate) struct ScopeGuard<'s, 'scope, 'env>(pub &'s Scope<'scope, 'env>);

impl Drop for ScopeGuard<'_, '_, '_> {
    fn drop(&mut self) {
        self.0.wait();
    }
}
