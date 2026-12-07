# Zero-Pool: Consistent High-Performance Thread Pool

A FIFO MPMC thread pool with a single global queue and cooperative memory reclamation.

[Miri verification report](tests/README.md)

## Key Features:

- **Zero locks** - lock-free
- **Zero queue limit** - unbounded
- **Zero channels** - no std/crossbeam channel overhead
- **Zero virtual dispatch** - function pointer dispatch avoids vtable lookups
- **Zero core spinning** - all event-based
- **Zero result transport cost** - tasks mutate caller-provided memory
- **Zero per-worker queues** - single global queue structure = perfect workload balancing
- **Zero external dependencies** - standard library only and stable Rust
- **Zero heap tracking overhead** - scoped tasks synchronize via stack-allocated counters (no `Arc` per task)

Using a result-via-parameters pattern means workers write results into caller-provided memory, removing thread transport overhead. The single global queue structure ensures optimal load balancing without the complexity of work-stealing or load redistribution algorithms.

## Benchmarks (AMD 5900X, Linux 7.3)
```text
rayon_heavy_compute        .  4,937,961.40 ns/iter (+/- 624,828.46)
zeropool_heavy_compute     .  4,809,604.20 ns/iter (+/- 328,263.88)
rayon_individual_tasks     .    763,079.00 ns/iter (+/-  57,975.28)
zeropool_individual_tasks  .    970,257.65 ns/iter (+/- 136,392.57)
rayon_overhead             .     31,659.24 ns/iter (+/-   1,755.99)
zeropool_overhead          .     26,546.01 ns/iter (+/-   4,149.52)
```

## Example Usage

### Creating a Pool (`global_pool`, `new`, `with_workers`)

`global_pool()` is the recommended default for most applications to avoid spawning multiple pools. Create an owned `ZeroPool` when you need deterministic shutdown on drop, a custom worker count, or workload isolation:

```rust
use std::num::NonZeroUsize;
use zero_pool::{ZeroPool, global_pool};

// Lazily initialized global singleton (uses available parallelism)
let global = global_pool();

// Owned pool using available parallelism (joins workers on drop)
let pool = ZeroPool::new();

// Owned pool with an explicit worker count
let custom = ZeroPool::with_workers(NonZeroUsize::new(4).unwrap());
```

### Mutable Tasks (`run_mut`)

Each task receives exclusive mutable access (`&mut T`, `T: Send`) to its own element and blocks until the batch completes:

```rust
use zero_pool::global_pool;

struct Params { iterations: usize, result: u64 }

fn compute(params: &mut Params) {
    let mut sum = 0;
    for i in 0..params.iterations { sum += i as u64; }
    params.result = sum;
}

let mut tasks: Vec<_> = (0..100)
    .map(|i| Params { iterations: 1000 + i * 10, result: 0 })
    .collect();

global_pool().run_mut(compute, &mut tasks);
println!("First result: {}", tasks[0].result);
```

### Read-Only Tasks (`run`)

Each task receives shared access (`&T`, `T: Sync`) and blocks until the batch completes:

```rust
use std::sync::atomic::{AtomicU64, Ordering};
use zero_pool::global_pool;

struct Params<'a> { value: u64, sum: &'a AtomicU64 }

fn accumulate(params: &Params<'_>) {
    params.sum.fetch_add(params.value, Ordering::Relaxed);
}

let sum = AtomicU64::new(0);
let tasks = [
    Params { value: 20, sum: &sum },
    Params { value: 22, sum: &sum },
];

global_pool().run(accumulate, &tasks);
assert_eq!(sum.load(Ordering::Relaxed), 42);
```

### Scoped Tasks (`Scope::run_mut` & `Scope::run`)

Submit multiple batches (including different types) without waiting for previous ones to finish. All submitted tasks automatically complete before `scope` returns:

```rust
use std::sync::atomic::{AtomicU64, Ordering};
use zero_pool::global_pool;

struct MultiplyParams { x: u64, y: u64, result: u64 }
fn multiply(p: &mut MultiplyParams) { p.result = p.x * p.y; }

struct SumParams<'a> { value: u64, sum: &'a AtomicU64 }
fn accumulate(p: &SumParams<'_>) { p.sum.fetch_add(p.value, Ordering::Relaxed); }

let sum = AtomicU64::new(0);
let mut mul_params = [MultiplyParams { x: 6, y: 7, result: 0 }];
let sum_params = [
    SumParams { value: 10, sum: &sum },
    SumParams { value: 20, sum: &sum },
];

global_pool().scope(|s| {
    // Both batches are queued without waiting; scope waits for all tasks before returning
    s.run_mut(multiply, &mut mul_params);
    s.run(accumulate, &sum_params);
});

assert_eq!(mul_params[0].result, 42);
assert_eq!(sum.load(Ordering::Relaxed), 30);
```

### Multi-Phase Scope Synchronization (`Scope::wait` & `Scope::is_complete`)

Call `s.wait()` mid-scope to synchronize between phases before submitting dependent tasks:

```rust
use std::sync::atomic::{AtomicU64, Ordering};
use zero_pool::global_pool;

struct AddParams<'a> { value: u64, total: &'a AtomicU64 }
fn add_to_total(p: &AddParams<'_>) {
    p.total.fetch_add(p.value, Ordering::Relaxed);
}

struct ScaleParams<'a> { factor: u64, total: &'a AtomicU64, result: u64 }
fn scale_total(p: &mut ScaleParams<'_>) {
    p.result = p.total.load(Ordering::Relaxed) * p.factor;
}

let total = AtomicU64::new(0);
let task1 = [AddParams { value: 10, total: &total }];
let task2 = [AddParams { value: 11, total: &total }];
let mut task3 = [ScaleParams { factor: 2, total: &total, result: 0 }];

global_pool().scope(|s| {
    // Submit the first two tasks without waiting
    s.run(add_to_total, &task1);
    s.run(add_to_total, &task2);

    // Manually wait before starting the third task
    s.wait();
    assert!(s.is_complete());

    // Third task sees the completed total from tasks 1 & 2
    s.run_mut(scale_total, &mut task3);
});

assert_eq!(task3[0].result, 42);
```

### Detached Tasks (`run_detached` & `run_detached_mut`)

Detached tasks are fire-and-forget (`unsafe`), so completion tracking and memory lifetime are up to the caller to guarantee — `params` must remain valid (and unaliased for `run_detached_mut`) until all workers have finished executing the task function. Because there is no built-in waiter, detached dispatch works well both for true fire-and-forget work and for custom synchronization patterns (such as DAG / graph executors) while reusing `global_pool()`. If you need to reclaim heap-allocated or mutable `params` after completion, dropping an owned `ZeroPool` guarantees all workers have exited first.

#### Fire-and-Forget Background Work (`run_detached`)

```rust
use zero_pool::global_pool;

struct LogEntry { level: &'static str, message: &'static str }

static EVENTS: [LogEntry; 2] = [
    LogEntry { level: "INFO", message: "server started" },
    LogEntry { level: "WARN", message: "cache cold" },
];

fn log_event(entry: &LogEntry) {
    println!("[{}] {}", entry.level, entry.message);
}

// Returns immediately while workers process the batch in the background.
// SAFETY: `EVENTS` is `'static`, so it remains valid for shared reads.
unsafe { global_pool().run_detached(log_event, &EVENTS[..]) };
```

#### Graph-Based Execution with a Custom Waiter (`run_detached`)

Workers can dynamically dispatch downstream nodes once their dependencies hit zero, using a custom completion signal so `global_pool()` can be reused indefinitely:

```rust
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::thread::{self, Thread};
use zero_pool::global_pool;

struct Node {
    input: u64,
    output: AtomicU64,
    remaining_deps: AtomicUsize,
    next: Option<usize>,
}

// DAG: Node 0 (15) and Node 1 (27) both feed into Node 2 (15 + 27 = 42)
static GRAPH: [Node; 3] = [
    Node { input: 15, output: AtomicU64::new(0), remaining_deps: AtomicUsize::new(0), next: Some(2) },
    Node { input: 27, output: AtomicU64::new(0), remaining_deps: AtomicUsize::new(0), next: Some(2) },
    Node { input: 0,  output: AtomicU64::new(0), remaining_deps: AtomicUsize::new(2), next: None },
];
static DONE: AtomicBool = AtomicBool::new(false);
static WAITER: OnceLock<Thread> = OnceLock::new();

fn run_node(node: &Node) {
    let value = match node.next {
        Some(_) => node.input,
        None => GRAPH[0].output.load(Ordering::Acquire) + GRAPH[1].output.load(Ordering::Acquire),
    };
    node.output.store(value, Ordering::Release);

    if let Some(next_idx) = node.next {
        if GRAPH[next_idx].remaining_deps.fetch_sub(1, Ordering::AcqRel) == 1 {
            // Last dependency finished — dispatch the downstream node
            // SAFETY: `GRAPH` is `'static`, so nodes stay valid for shared reads.
            unsafe { global_pool().run_detached(run_node, &GRAPH[next_idx..=next_idx]) };
        }
    } else {
        DONE.store(true, Ordering::Release);
        if let Some(t) = WAITER.get() {
            t.unpark();
        }
    }
}

WAITER.get_or_init(thread::current);

// Dispatch the two root nodes; node 2 is triggered automatically when both finish.
// SAFETY: `GRAPH` is `'static`, so nodes stay valid for shared reads.
unsafe { global_pool().run_detached(run_node, &GRAPH[0..2]) };

while !DONE.load(Ordering::Acquire) {
    thread::park();
}
assert_eq!(GRAPH[2].output.load(Ordering::Acquire), 42);
```
