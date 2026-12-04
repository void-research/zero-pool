#![feature(test)]
extern crate test;

mod common;
use common::TASK_COUNT;

use std::hint::black_box;
use test::Bencher;
use zero_pool::ZeroPool;

fn index_task_fn(result: &mut u64) {
    *result = 42;
}

#[bench]
fn overhead(b: &mut Bencher) {
    let pool = ZeroPool::new();

    b.iter(|| {
        let mut results = vec![0; TASK_COUNT];

        pool.run_mut(index_task_fn, &mut results);

        black_box(results);
    });
}
