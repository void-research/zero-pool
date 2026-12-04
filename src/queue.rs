use crate::retired_list::RetiredList;
use crate::task_batch::TaskBatch;
use crate::{PaddedType, TaskParamPointer};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicUsize, Ordering, fence};
use std::thread::{self, JoinHandle};

const NOT_IN_CRITICAL: usize = usize::MAX;
pub const EPOCH_MASK: usize = usize::MAX >> 1; // use only lower bits for epoch
pub const EPOCH_MASK_HALF: usize = EPOCH_MASK / 2;

const STATE_RUNNING: u8 = 0;
const STATE_SLEEPING: u8 = 1;
const STATE_NOTIFIED: u8 = 2;

pub struct Queue {
    head: PaddedType<AtomicPtr<TaskBatch>>,
    tail: PaddedType<AtomicPtr<TaskBatch>>,
    global_epoch: PaddedType<AtomicUsize>,
    pub local_epochs: Box<[PaddedType<AtomicUsize>]>,
    pub worker_states: Box<[PaddedType<AtomicU8>]>,
    shutdown: AtomicBool,
}

impl Queue {
    pub fn new(worker_count: usize) -> Self {
        let anchor = unsafe { TaskBatch::new(|_: &mut u8| {}, &mut [], None) };

        let local_epochs = (0..worker_count)
            .map(|_| PaddedType(AtomicUsize::new(NOT_IN_CRITICAL)))
            .collect();

        let worker_states = (0..worker_count)
            .map(|_| PaddedType(AtomicU8::new(STATE_RUNNING)))
            .collect();

        Queue {
            head: PaddedType(AtomicPtr::new(anchor)),
            tail: PaddedType(AtomicPtr::new(anchor)),
            global_epoch: PaddedType(AtomicUsize::new(0)),
            local_epochs,
            worker_states,
            shutdown: AtomicBool::new(false),
        }
    }

    pub fn enqueue(
        &self,
        batch: *mut TaskBatch,
        count: usize,
        workers: &[JoinHandle<RetiredList>],
    ) {
        let prev_tail = self.tail.swap(batch, Ordering::AcqRel);
        unsafe {
            (*prev_tail).links.next.store(batch, Ordering::Release);
        }

        let mut remaining = count.min(workers.len());

        for (state, handle) in self.worker_states.iter().zip(workers.iter()) {
            if state.swap(STATE_NOTIFIED, Ordering::Release) == STATE_SLEEPING {
                handle.thread().unpark();
                remaining -= 1;
                if remaining == 0 {
                    break;
                }
            }
        }
    }

    pub fn get_next_batch(
        &self,
        local_epoch: &AtomicUsize,
        retired_list: &mut RetiredList,
    ) -> Option<(&TaskBatch, TaskParamPointer)> {
        let global_epoch = self.global_epoch.load(Ordering::Relaxed) & EPOCH_MASK;
        // if our epoch is already current then avoid the SeqCst barrier
        if local_epoch.load(Ordering::Relaxed) != global_epoch {
            // publish epoch before touching queue nodes to prevent reclamation races
            local_epoch.store(global_epoch, Ordering::Relaxed);
            fence(Ordering::SeqCst);
        }

        let mut current = self.head.load(Ordering::Acquire);

        loop {
            let batch = unsafe { &*current };

            if let Some(param) = batch.claim_next_param() {
                return Some((batch, param));
            }

            let next = batch.links.next.load(Ordering::Acquire);
            if next.is_null() {
                return None;
            }

            match self.head.compare_exchange_weak(
                current,
                next,
                Ordering::Release,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    // safety, fetch a fresh epoch while unlinking to prevent preemption use after free
                    let fresh_epoch = self.global_epoch.load(Ordering::Relaxed) & EPOCH_MASK;
                    retired_list.push(current, fresh_epoch);
                    current = next;
                }
                Err(new_head) => {
                    current = new_head;
                }
            }
        }
    }

    // wait until work is available or shutdown
    // returns true if work is available, false if shutdown
    pub fn wait_for_work(&self, local_epoch: &AtomicUsize, worker_state: &AtomicU8) -> bool {
        loop {
            if self.shutdown.load(Ordering::Acquire) {
                return false;
            }

            if worker_state
                .compare_exchange(
                    STATE_RUNNING,
                    STATE_SLEEPING,
                    Ordering::Relaxed,
                    Ordering::Acquire,
                )
                .is_err()
            {
                worker_state.swap(STATE_RUNNING, Ordering::Acquire);
                return true;
            }

            local_epoch.store(NOT_IN_CRITICAL, Ordering::Relaxed);

            thread::park();

            if worker_state.swap(STATE_RUNNING, Ordering::Acquire) == STATE_NOTIFIED {
                return true;
            }
        }
    }

    pub fn advance_and_min_epoch(&self) -> usize {
        let global_epoch = self
            .global_epoch
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);

        let mut min_epoch = global_epoch & EPOCH_MASK;

        // make sure we see the most recent local_epochs
        fence(Ordering::SeqCst);

        for local_epoch in &self.local_epochs {
            let e = local_epoch.load(Ordering::Relaxed);
            // determine if e is older than min_epoch in the circular buffer.
            // the check (min - e) < HALF handles wrap-around
            if e != NOT_IN_CRITICAL && (min_epoch.wrapping_sub(e) & EPOCH_MASK < EPOCH_MASK_HALF) {
                min_epoch = e;
            }
        }
        min_epoch
    }

    pub fn shutdown(&self, workers: &[JoinHandle<RetiredList>]) {
        self.shutdown.store(true, Ordering::Release);

        for handle in workers {
            handle.thread().unpark();
        }
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        let mut current = self.head.load(Ordering::Relaxed);
        while !current.is_null() {
            let batch = unsafe { Box::from_raw(current) };
            current = batch.links.next.load(Ordering::Relaxed);
        }
    }
}
