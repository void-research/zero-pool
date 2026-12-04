use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
    thread::{self, JoinHandle},
};

use crate::{queue::Queue, retired_list::RetiredList};

pub fn spawn_worker(id: usize, queue: Arc<Queue>) -> JoinHandle<RetiredList> {
    thread::Builder::new()
        .name(format!("zp{id}"))
        .spawn(move || {
            let mut retired = RetiredList::new();
            let local_epoch = &queue.local_epochs[id];
            let worker_state = &queue.worker_states[id];

            loop {
                if !queue.wait_for_work(local_epoch, worker_state) {
                    break;
                }

                while let Some((batch, first_param)) =
                    queue.get_next_batch(local_epoch, &mut retired)
                {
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

                    retired.try_clean(&queue, local_epoch);
                }
            }

            retired
        })
        .expect("spawn failed")
}
