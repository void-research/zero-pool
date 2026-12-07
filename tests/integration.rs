use std::{
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};
use zero_pool::ZeroPool;

struct TaskParams {
    value: u64,
    result: u64,
}

fn compute_task(params: &mut TaskParams) {
    params.result = params.value * 2 + 1;
}

struct SharedParams<'a> {
    value: u64,
    sum: &'a AtomicU64,
}

fn accumulate_task(params: &SharedParams<'_>) {
    params.sum.fetch_add(params.value, Ordering::Relaxed);
}

#[test]
fn test_basic_functionality() {
    let pool = ZeroPool::new();
    let mut params = [TaskParams {
        value: 42,
        result: 0,
    }];

    pool.run_mut(compute_task, &mut params);

    assert_eq!(params[0].result, 85);
}

#[test]
fn test_read_only_run_and_scope() {
    let pool = ZeroPool::new();
    let sum = AtomicU64::new(0);
    let p1 = [
        SharedParams {
            value: 10,
            sum: &sum,
        },
        SharedParams {
            value: 20,
            sum: &sum,
        },
    ];
    let p2 = [SharedParams {
        value: 12,
        sum: &sum,
    }];

    pool.run(accumulate_task, &p1);
    assert_eq!(sum.load(Ordering::Relaxed), 30);

    pool.scope(|s| {
        s.run(accumulate_task, &p1);
        s.run(accumulate_task, &p2);
    });
    assert_eq!(sum.load(Ordering::Relaxed), 72);
}

// Excluded under Miri: `global_pool()` is stored in a static `OnceLock`, so its worker
// threads are intentionally not joined until process exit. Skipping this under Miri
// allows running the entire test suite with memory leak detection.
#[test]
#[cfg(not(miri))]
fn test_global_pool_usage() {
    let pool = zero_pool::global_pool();
    let mut params = [
        TaskParams {
            value: 21,
            result: 0,
        },
        TaskParams {
            value: 22,
            result: 0,
        },
    ];

    pool.run_mut(compute_task, &mut params);

    assert_eq!(params[0].result, 43);
    assert_eq!(params[1].result, 45);
    assert!(
        std::ptr::eq(pool, zero_pool::global_pool()),
        "Global pool should be a singleton"
    );
}

#[test]
fn test_batch_submission() {
    let pool = ZeroPool::new();
    let count = 100u64;
    let mut tasks: Vec<_> = (0..count)
        .map(|i| TaskParams {
            value: i,
            result: 0,
        })
        .collect();

    pool.run_mut(compute_task, &mut tasks);

    for (i, task) in tasks.iter().enumerate() {
        assert_eq!(
            task.result,
            (i as u64) * 2 + 1,
            "Task {i} computed incorrect value"
        );
    }
}

#[test]
fn test_empty_batch_submission() {
    let pool = ZeroPool::new();
    pool.run_mut(compute_task, &mut []);
    pool.run(accumulate_task, &[]);
}

#[test]
fn test_worker_counts() {
    for worker_count in [1, 2, 4] {
        let pool = ZeroPool::with_workers(NonZeroUsize::new(worker_count).unwrap());
        let task_count = worker_count * 10;
        let mut tasks: Vec<_> = (0..task_count)
            .map(|i| TaskParams {
                value: i as u64,
                result: 0,
            })
            .collect();

        pool.run_mut(compute_task, &mut tasks);

        for (i, task) in tasks.iter().enumerate() {
            assert_eq!(
                task.result,
                (i as u64) * 2 + 1,
                "Worker count {worker_count}, task {i} failed"
            );
        }
    }
}

#[test]
fn test_pool_lifecycle_and_recreation() {
    for _ in 0..3 {
        let pool = ZeroPool::new();
        let mut tasks: Vec<_> = (0..20u64)
            .map(|i| TaskParams {
                value: i,
                result: 0,
            })
            .collect();

        pool.run_mut(compute_task, &mut tasks);

        for (i, task) in tasks.iter().enumerate() {
            assert_eq!(task.result, (i as u64) * 2 + 1);
        }
    }
}

#[test]
fn test_scope() {
    let pool = ZeroPool::new();
    let mut p1 = [TaskParams {
        value: 10,
        result: 0,
    }];
    let mut p2 = [TaskParams {
        value: 20,
        result: 0,
    }];

    pool.scope(|s| {
        s.run_mut(compute_task, &mut p1);
        s.run_mut(compute_task, &mut p2);
    });

    assert_eq!(p1[0].result, 21);
    assert_eq!(p2[0].result, 41);
}

#[test]
fn test_scope_wait_and_is_complete() {
    let pool = ZeroPool::new();

    // Phase 1
    let mut p1 = [TaskParams {
        value: 5,
        result: 0,
    }];
    pool.scope(|s| {
        s.run_mut(compute_task, &mut p1);
        s.wait();
        assert!(s.is_complete());
    });

    // Phase 2 using phase 1's output
    let mut p2 = [TaskParams {
        value: p1[0].result,
        result: 0,
    }];
    pool.run_mut(compute_task, &mut p2);

    assert_eq!(p1[0].result, 11);
    assert_eq!(p2[0].result, 23);
}

#[test]
fn test_scope_panic_safety() {
    let pool = ZeroPool::new();
    let mut p1 = [TaskParams {
        value: 10,
        result: 0,
    }];

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pool.scope(|s| {
            s.run_mut(compute_task, &mut p1);
            panic!("intentional panic inside scope");
        });
    }));

    assert!(result.is_err());
    assert_eq!(
        p1[0].result, 21,
        "Task should complete even when scope closure panics"
    );
}

#[test]
fn test_worker_panic_propagation() {
    fn maybe_panic(val: &mut u64) {
        assert!(*val != 5, "boom from worker");
        *val *= 2;
    }

    let pool = ZeroPool::with_workers(NonZeroUsize::new(2).unwrap());
    let mut items: Vec<u64> = (0..16).collect();

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pool.run_mut(maybe_panic, &mut items);
    }));

    let err = result.expect_err("worker panic should propagate to caller");
    assert_eq!(err.downcast_ref::<&str>(), Some(&"boom from worker"));

    // Pool and workers remain healthy after panic
    let mut check = [
        TaskParams {
            value: 7,
            result: 0,
        },
        TaskParams {
            value: 8,
            result: 0,
        },
    ];
    pool.run_mut(compute_task, &mut check);
    assert_eq!(check[0].result, 15);
    assert_eq!(check[1].result, 17);
}

#[test]
fn test_multiple_concurrent_worker_panics() {
    fn always_panic(_: &mut u64) {
        panic!("multi boom");
    }

    let pool = ZeroPool::with_workers(NonZeroUsize::new(4).unwrap());
    let mut items = [0u64; 16];

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pool.run_mut(always_panic, &mut items);
    }));

    let err = result.expect_err("panic should propagate without leaking extra payloads");
    assert_eq!(err.downcast_ref::<&str>(), Some(&"multi boom"));
}

#[test]
fn test_scope_closure_and_worker_both_panic() {
    fn worker_panic(_: &mut u64) {
        panic!("worker panic");
    }

    let pool = ZeroPool::with_workers(NonZeroUsize::new(2).unwrap());
    let mut items = [0u64; 8];

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pool.scope(|s| {
            s.run_mut(worker_panic, &mut items);
            panic!("closure panic");
        });
    }));

    let err = result.expect_err("closure panic should unwind without double-panic abort");
    assert_eq!(err.downcast_ref::<&str>(), Some(&"closure panic"));
}

#[test]
fn test_single_item_panic_propagation() {
    fn always_panic(_: &mut u64) {
        panic!("single boom");
    }

    let pool = ZeroPool::with_workers(NonZeroUsize::new(2).unwrap());

    let mut item = [0u64];
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        pool.run_mut(always_panic, &mut item);
    }));
    let err = result.expect_err("single-item panic should unwind to caller");
    assert_eq!(err.downcast_ref::<&str>(), Some(&"single boom"));

    struct DropRunner<'a>(&'a ZeroPool);
    impl Drop for DropRunner<'_> {
        fn drop(&mut self) {
            let mut item = [0u64];
            self.0.run_mut(always_panic, &mut item);
        }
    }

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = DropRunner(&pool);
        panic!("outer panic");
    }));
    let err = result.expect_err("outer panic should unwind without double-panic abort");
    assert_eq!(err.downcast_ref::<&str>(), Some(&"outer panic"));
}

#[test]
fn test_detached_submission() {
    let pool = ZeroPool::new();
    let completed = Arc::new(AtomicUsize::new(0));

    let ptr = Box::into_raw(Box::new(completed.clone()));
    unsafe {
        pool.run_detached(
            |counter: &Arc<AtomicUsize>| {
                counter.fetch_add(1, Ordering::Relaxed);
            },
            std::ptr::slice_from_raw_parts(ptr, 1),
        );
    }

    while completed.load(Ordering::Acquire) < 1 {
        std::thread::yield_now();
    }

    drop(pool);

    unsafe {
        drop(Box::from_raw(ptr));
    }
}

#[test]
fn test_detached_mut_submission() {
    struct DetachedMut {
        value: u64,
        done: Arc<AtomicUsize>,
    }

    let pool = ZeroPool::new();
    let done = Arc::new(AtomicUsize::new(0));
    let ptr = Box::into_raw(Box::new(DetachedMut {
        value: 21,
        done: done.clone(),
    }));

    unsafe {
        pool.run_detached_mut(
            |item: &mut DetachedMut| {
                item.value *= 2;
                item.done.fetch_add(1, Ordering::Release);
            },
            std::ptr::slice_from_raw_parts_mut(ptr, 1),
        );
    }

    while done.load(Ordering::Acquire) < 1 {
        std::thread::yield_now();
    }

    drop(pool);

    let item = unsafe { Box::from_raw(ptr) };
    assert_eq!(item.value, 42);
}

#[test]
fn test_detached_batch_submission() {
    let pool = ZeroPool::new();
    let completed = Arc::new(AtomicUsize::new(0));

    let count = 20;
    let batch: Box<[Arc<AtomicUsize>]> = (0..count).map(|_| completed.clone()).collect();
    let ptr = Box::into_raw(batch);

    unsafe {
        pool.run_detached(
            |counter: &Arc<AtomicUsize>| {
                counter.fetch_add(1, Ordering::Relaxed);
            },
            ptr,
        );
    }

    while completed.load(Ordering::Acquire) < count {
        std::thread::yield_now();
    }

    drop(pool);

    unsafe {
        drop(Box::from_raw(ptr));
    }
}

#[test]
fn test_detached_panic_keeps_pool_healthy() {
    let pool = ZeroPool::with_workers(NonZeroUsize::new(2).unwrap());
    let ptr = Box::into_raw(Box::new(0u64));

    unsafe {
        pool.run_detached(
            |_: &u64| {
                panic!("detached boom");
            },
            std::ptr::slice_from_raw_parts(ptr, 1),
        );
    }

    // Subsequent work must still run on healthy workers
    let mut check = [
        TaskParams {
            value: 9,
            result: 0,
        },
        TaskParams {
            value: 10,
            result: 0,
        },
    ];
    pool.run_mut(compute_task, &mut check);
    assert_eq!(check[0].result, 19);
    assert_eq!(check[1].result, 21);

    drop(pool);
    unsafe {
        drop(Box::from_raw(ptr));
    }
}

#[test]
fn test_concurrent_producers() {
    let pool = Arc::new(ZeroPool::with_workers(NonZeroUsize::new(4).unwrap()));
    let handles: Vec<_> = (0..4)
        .map(|producer_id| {
            let pool = pool.clone();
            std::thread::spawn(move || {
                let mut tasks: Vec<_> = (0..20)
                    .map(|i| TaskParams {
                        value: (producer_id * 100 + i) as u64,
                        result: 0,
                    })
                    .collect();
                pool.run_mut(compute_task, &mut tasks);
                for (i, task) in tasks.iter().enumerate() {
                    assert_eq!(task.result, ((producer_id * 100 + i) as u64) * 2 + 1);
                }
            })
        })
        .collect();

    for handle in handles {
        handle.join().unwrap();
    }
}

#[test]
fn test_consecutive_batches() {
    let pool = ZeroPool::new();
    let batch_size = 10;

    for round in 0..3 {
        let mut tasks: Vec<_> = (0..batch_size)
            .map(|i| TaskParams {
                value: (round * 100 + i) as u64,
                result: 0,
            })
            .collect();

        pool.run_mut(compute_task, &mut tasks);

        for (i, task) in tasks.iter().enumerate() {
            assert_eq!(task.result, ((round * 100 + i) as u64) * 2 + 1);
        }
    }
}

#[test]
fn test_reclaim_trigger() {
    // >256 submissions for each worker
    let pool = ZeroPool::with_workers(NonZeroUsize::new(2).unwrap());
    let mut params = [
        TaskParams {
            value: 1,
            result: 0,
        },
        TaskParams {
            value: 2,
            result: 0,
        },
    ];

    for _ in 0..550 {
        pool.run_mut(compute_task, &mut params);
    }
    assert_eq!(params[0].result, 3);
    assert_eq!(params[1].result, 5);
}
