use std::any::Any;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use std::thread::Thread;

use crate::{PaddedType, TaskFnPointer, TaskParamPointer};

pub struct ScopeWaiter {
    pub counter: AtomicUsize,
    pub panic: AtomicPtr<Box<dyn Any + Send>>,
}

#[repr(align(64))]
pub struct BatchLinks {
    pub next: AtomicPtr<TaskBatch>,
    // used only by thread that takes ownership for reclamation
    // but because of retagging/aliasing rules needs either unsafecell or atomic to pass MIRI.
    // should be the same machine instruction regardless of choice with Relaxed ordering.
    pub retired_epoch: AtomicUsize,
    pub retired_next: AtomicPtr<TaskBatch>,
}

pub struct TaskBatch {
    next_byte_offset: PaddedType<AtomicUsize>,
    pub links: BatchLinks,
    pub fn_ptr: TaskFnPointer,
    params_ptr: TaskParamPointer,
    param_stride: usize,
    params_total_bytes: usize,
    waiter: Option<(*const ScopeWaiter, Thread)>,
}

const _: () = assert!(std::mem::size_of::<TaskBatch>() == 192);

impl TaskBatch {
    pub unsafe fn new<T>(
        task_fn: fn(&mut T),
        params: *mut [T],
        waiter: Option<(*const ScopeWaiter, Thread)>,
    ) -> *mut Self {
        const {
            assert!(
                std::mem::size_of::<T>() > 0,
                "zero-sized task parameters are not supported"
            );
        }

        Box::into_raw(Box::new(Self {
            next_byte_offset: PaddedType(AtomicUsize::new(0)),
            links: BatchLinks {
                next: AtomicPtr::new(std::ptr::null_mut()),
                retired_epoch: AtomicUsize::new(0),
                retired_next: AtomicPtr::new(std::ptr::null_mut()),
            },
            fn_ptr: unsafe { std::mem::transmute::<fn(&mut T), TaskFnPointer>(task_fn) },
            params_ptr: unsafe { NonNull::new_unchecked(params.cast::<T>()).cast() },
            param_stride: std::mem::size_of::<T>(),
            params_total_bytes: std::mem::size_of::<T>() * params.len(),
            waiter,
        }))
    }

    pub fn complete_many(&self, count: usize) {
        if let Some((waiter, thread)) = &self.waiter
            && unsafe { (**waiter).counter.fetch_sub(count, Ordering::Release) } == count
        {
            thread.unpark();
        }
    }

    #[cold]
    #[inline(never)]
    pub fn record_panic(&self, payload: Box<dyn Any + Send>) {
        if let Some((waiter, _)) = &self.waiter {
            let raw = Box::into_raw(Box::new(payload));
            if unsafe {
                (**waiter).panic.compare_exchange(
                    std::ptr::null_mut(),
                    raw,
                    Ordering::Release,
                    Ordering::Relaxed,
                )
            }
            .is_err()
            {
                unsafe {
                    drop(Box::from_raw(raw));
                }
            }
        }
    }

    pub fn claim_next_param(&self) -> Option<TaskParamPointer> {
        let byte_offset = self
            .next_byte_offset
            .fetch_add(self.param_stride, Ordering::Relaxed);

        if byte_offset >= self.params_total_bytes {
            return None;
        }

        unsafe { Some(self.params_ptr.add(byte_offset)) }
    }
}
