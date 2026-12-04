use crate::queue::{EPOCH_MASK, EPOCH_MASK_HALF, Queue};
use crate::task_batch::TaskBatch;
use std::sync::atomic::{AtomicUsize, Ordering};

pub struct RetiredList {
    head: *mut TaskBatch,
    tail: *mut TaskBatch,
    unstamped: *mut TaskBatch,
    tick: u8,
}

// SAFETY: A `RetiredList` is only transferred to the dropping thread when a worker
// exits, and its batches are only freed once all workers have been joined.
unsafe impl Send for RetiredList {}

impl RetiredList {
    pub fn new() -> Self {
        RetiredList {
            head: std::ptr::null_mut(),
            tail: std::ptr::null_mut(),
            unstamped: std::ptr::null_mut(),
            tick: 0,
        }
    }

    pub fn push(&mut self, batch: *mut TaskBatch) {
        unsafe {
            if self.head.is_null() {
                self.head = batch;
            } else {
                (*self.tail)
                    .links
                    .retired_next
                    .store(batch, Ordering::Relaxed);
            }
            if self.unstamped.is_null() {
                self.unstamped = batch;
            }
            self.tail = batch;
        }
    }

    pub fn try_clean(&mut self, queue: &Queue, local_epoch: &AtomicUsize) {
        self.tick = self.tick.wrapping_add(1);
        if self.tick == 0 {
            self.clean(queue, local_epoch);
        }
    }

    #[cold]
    #[inline(never)]
    fn clean(&mut self, queue: &Queue, local_epoch: &AtomicUsize) {
        if self.head.is_null() {
            return;
        }

        let (stamp_epoch, safe_epoch) = queue.advance_and_min_epoch(local_epoch);

        // stamp all nodes retired since the last clean with the epoch before
        // advancing. seaders observing any later epoch synchronize with the
        // advance and cannot see nodes unlinked before it
        let mut cursor = self.unstamped;
        while !cursor.is_null() {
            unsafe {
                (*cursor)
                    .links
                    .retired_epoch
                    .store(stamp_epoch, Ordering::Relaxed);
                cursor = (*cursor).links.retired_next.load(Ordering::Relaxed);
            }
        }
        self.unstamped = std::ptr::null_mut();

        let mut current = self.head;

        // list is chronologically sorted; reclaim prefix only
        while !current.is_null() {
            let node_epoch = unsafe { (*current).links.retired_epoch.load(Ordering::Relaxed) };
            if safe_epoch.wrapping_sub(node_epoch).wrapping_sub(1) & EPOCH_MASK
                < (EPOCH_MASK_HALF - 1)
            {
                let batch = unsafe { Box::from_raw(current) };
                current = batch.links.retired_next.load(Ordering::Relaxed);
            } else {
                break;
            }
        }

        self.head = current;
        if current.is_null() {
            self.tail = std::ptr::null_mut();
        }
    }
}

impl Drop for RetiredList {
    fn drop(&mut self) {
        let mut current = self.head;
        while !current.is_null() {
            let batch = unsafe { Box::from_raw(current) };
            current = batch.links.retired_next.load(Ordering::Relaxed);
        }
    }
}
