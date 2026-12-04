use crate::queue::Queue;
use crate::task_batch::TaskBatch;
use std::sync::atomic::{AtomicU64, Ordering};

pub struct RetiredList {
    ready: *mut TaskBatch,
    ready_epoch: u64,
    pending: *mut TaskBatch,
    tick: u8,
}

// SAFETY: A `RetiredList` is only transferred to the dropping thread when a worker
// exits, and its batches are only freed once all workers have been joined.
unsafe impl Send for RetiredList {}

impl RetiredList {
    pub fn new() -> Self {
        RetiredList {
            ready: std::ptr::null_mut(),
            ready_epoch: 0,
            pending: std::ptr::null_mut(),
            tick: 0,
        }
    }

    pub fn push(&mut self, batch: *mut TaskBatch) {
        unsafe {
            (*batch).retired_next.store(self.pending, Ordering::Relaxed);
        }
        self.pending = batch;
    }

    pub fn try_clean(&mut self, queue: &Queue, local_epoch: &AtomicU64) {
        self.tick = self.tick.wrapping_add(1);
        if self.tick == 0 {
            self.clean(queue, local_epoch);
        }
    }

    #[cold]
    #[inline(never)]
    fn clean(&mut self, queue: &Queue, local_epoch: &AtomicU64) {
        if self.ready.is_null() && self.pending.is_null() {
            return;
        }

        let (stamp_epoch, safe_epoch) = queue.advance_and_min_epoch(local_epoch);

        if !self.ready.is_null() && self.ready_epoch < safe_epoch {
            let ready = self.ready;
            self.ready = std::ptr::null_mut();
            free_list(ready);
        }

        if self.ready.is_null() && !self.pending.is_null() {
            let pending = self.pending;
            self.pending = std::ptr::null_mut();
            if stamp_epoch < safe_epoch {
                free_list(pending);
            } else {
                self.ready = pending;
                self.ready_epoch = stamp_epoch;
            }
        }
    }
}

impl Drop for RetiredList {
    fn drop(&mut self) {
        free_list(self.ready);
        free_list(self.pending);
    }
}

fn free_list(mut current: *mut TaskBatch) {
    while !current.is_null() {
        let batch = unsafe { Box::from_raw(current) };
        current = batch.retired_next.load(Ordering::Relaxed);
    }
}
