use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::atomic::{AtomicU8, AtomicU64},
};

use crate::{queue::Queue, retired_list::RetiredList};

// so the spawn closure doesn't consume registers and cause stack spills
#[inline(never)]
pub fn worker_loop(queue: &Queue, local_epoch: &AtomicU64, worker_state: &AtomicU8) -> RetiredList {
    let mut retired = RetiredList::new();

    while queue.wait_for_work(local_epoch, worker_state) {
        while let Some((batch, first_param)) = queue.get_next_batch(local_epoch, &mut retired) {
            let mut completed = 1;
            let result = catch_unwind(AssertUnwindSafe(|| {
                (batch.fn_ptr)(first_param);

                while let Some(param) = batch.claim_next_param() {
                    completed += 1;
                    (batch.fn_ptr)(param);
                }
            }));

            if let Err(payload) = result {
                batch.record_panic(payload);
            }

            batch.complete_many(completed);

            retired.try_clean(queue, local_epoch);
        }
    }

    retired
}
