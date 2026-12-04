#![feature(test)]
extern crate test;

mod common;
use common::INDIVIDUAL_TASK_COUNT;

use std::hint::black_box;
use test::Bencher;
use zero_pool::ZeroPool;

fn index_task_fn(result: &mut u64) {
    *result = 42;
}

#[bench]
fn individual_tasks(b: &mut Bencher) {
    let pool = ZeroPool::new();

    b.iter(|| {
        let mut results = vec![0; INDIVIDUAL_TASK_COUNT];

        pool.scope(|s| {
            for result in &mut results {
                s.run_mut(index_task_fn, std::slice::from_mut(result));
            }
        });

        black_box(results);
    });
}
