#![feature(test)]
extern crate test;

mod common;
use common::{HEAVY_COMPUTE_WORK_AMOUNT, TASK_COUNT};

use std::hint::black_box;
use test::Bencher;
use zero_pool::ZeroPool;

fn heavy_compute_task_fn(slot: &mut u64) {
    let mut sum: u64 = 0;
    let mut x = *slot;

    for _ in 0..HEAVY_COMPUTE_WORK_AMOUNT {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        sum = sum.wrapping_add(x);

        if x.is_multiple_of(3) {
            sum = sum.wrapping_mul(17);
        } else if x.is_multiple_of(7) {
            sum = sum.wrapping_add(x >> 8);
        }
    }

    *slot = sum;
}

#[bench]
fn heavy_compute(b: &mut Bencher) {
    let pool = ZeroPool::new();

    let seeds: Vec<u64> = (0..TASK_COUNT)
        .map(|i| {
            let mut seed = i as u64;
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            seed
        })
        .collect();

    b.iter(|| {
        let mut results = seeds.clone();

        pool.run_mut(heavy_compute_task_fn, &mut results);

        black_box(results);
    });
}
