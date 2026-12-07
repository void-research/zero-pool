# Miri Verification

**Last Verified:** Zero-Pool v0.10.1

This directory contains integration tests verified by **Miri** (Rust's MIR interpreter) to ensure the thread pool is free of data races, deadlocks, memory leaks, and undefined behavior.

## Usage

Run the following command with Nightly Rust:

```bash
MIRIFLAGS="-Zmiri-tree-borrows -Zmiri-preemption-rate=1" cargo +nightly miri test
```

### Flags Explained
* **`-Zmiri-tree-borrows`**: Uses the Tree Borrows aliasing model, which verifies the library's function pointer erasure and shared/mutable slice dispatch.
* **`-Zmiri-preemption-rate=1`**: Forces a context switch at every possible opportunity to maximize race condition detection.

## Verification Log (Default Stacked Borrows)
```text
MIRIFLAGS="-Zmiri-preemption-rate=1" cargo +nightly miri test
    Finished `test` profile [unoptimized + partial debuginfo] target(s) in 0.00s
     Running unittests src/lib.rs (target/miri/x86_64-unknown-linux-gnu/debug/build/zero-pool/a676d4ad7df17a8a/out/zero_pool-a676d4ad7df17a8a)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.03s

     Running tests/integration.rs (target/miri/x86_64-unknown-linux-gnu/debug/build/zero-pool/2995cd8601164797/out/integration-2995cd8601164797)

running 20 tests
test test_basic_functionality ... ok
test test_batch_submission ... ok
test test_concurrent_producers ... ok
test test_consecutive_batches ... ok
test test_detached_batch_submission ... ok
test test_detached_mut_submission ... ok
test test_detached_panic_keeps_pool_healthy ... ok
test test_detached_submission ... ok
test test_empty_batch_submission ... ok
test test_multiple_concurrent_worker_panics ... ok
test test_pool_lifecycle_and_recreation ... ok
test test_read_only_run_and_scope ... ok
test test_reclaim_trigger ... ok
test test_scope ... ok
test test_scope_closure_and_worker_both_panic ... ok
test test_scope_panic_safety ... ok
test test_scope_wait_and_is_complete ... ok
test test_single_item_panic_propagation ... ok
test test_worker_counts ... ok
test test_worker_panic_propagation ... ok

test result: ok. 20 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 13.87s

   Doc-tests zero_pool

running 6 tests
test src/pool.rs - pool::ZeroPool::new (line 35) ... ok
test src/lib.rs - (line 8) ... ok
test src/pool.rs - pool::ZeroPool::run_mut (line 137) ... ok
test src/pool.rs - pool::ZeroPool::run (line 108) ... ok
test src/pool.rs - pool::ZeroPool::scope (line 77) ... ok
test src/pool.rs - pool::ZeroPool::with_workers (line 53) ... ok

test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.18s

all doctests ran in 0.19s; merged doctests compilation took 0.01s
```

## Verification Log (Tree Borrows)
```text
MIRIFLAGS="-Zmiri-tree-borrows -Zmiri-preemption-rate=1" cargo +nightly miri test
    Finished `test` profile [unoptimized + partial debuginfo] target(s) in 0.00s
     Running unittests src/lib.rs (target/miri/x86_64-unknown-linux-gnu/debug/build/zero-pool/a676d4ad7df17a8a/out/zero_pool-a676d4ad7df17a8a)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.03s

     Running tests/integration.rs (target/miri/x86_64-unknown-linux-gnu/debug/build/zero-pool/2995cd8601164797/out/integration-2995cd8601164797)

running 20 tests
test test_basic_functionality ... ok
test test_batch_submission ... ok
test test_concurrent_producers ... ok
test test_consecutive_batches ... ok
test test_detached_batch_submission ... ok
test test_detached_mut_submission ... ok
test test_detached_panic_keeps_pool_healthy ... ok
test test_detached_submission ... ok
test test_empty_batch_submission ... ok
test test_multiple_concurrent_worker_panics ... ok
test test_pool_lifecycle_and_recreation ... ok
test test_read_only_run_and_scope ... ok
test test_reclaim_trigger ... ok
test test_scope ... ok
test test_scope_closure_and_worker_both_panic ... ok
test test_scope_panic_safety ... ok
test test_scope_wait_and_is_complete ... ok
test test_single_item_panic_propagation ... ok
test test_worker_counts ... ok
test test_worker_panic_propagation ... ok

test result: ok. 20 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 13.61s

   Doc-tests zero_pool

running 6 tests
test src/pool.rs - pool::ZeroPool::new (line 35) ... ok
test src/lib.rs - (line 8) ... ok
test src/pool.rs - pool::ZeroPool::run_mut (line 137) ... ok
test src/pool.rs - pool::ZeroPool::run (line 108) ... ok
test src/pool.rs - pool::ZeroPool::scope (line 77) ... ok
test src/pool.rs - pool::ZeroPool::with_workers (line 53) ... ok

test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.19s

all doctests ran in 0.20s; merged doctests compilation took 0.01s
```