//! Scheduler tests with kernel threads.

use super::TestCase;
use crate::check;
use crate::task;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

static SEEN_HARTS: AtomicUsize = AtomicUsize::new(0);

fn hart_recorder(_: usize) {
    let t0 = crate::timer::now_us();
    while crate::timer::now_us() - t0 < 30_000 {
        crate::cpu::push_off();
        let h = crate::cpu::cpuid();
        crate::cpu::pop_off();
        SEEN_HARTS.fetch_or(1 << h, Ordering::SeqCst);
        core::hint::spin_loop();
    }
}

fn test_threads_use_all_harts() -> Result<(), &'static str> {
    let n = crate::ncpus();
    SEEN_HARTS.store(0, Ordering::SeqCst);
    let tids: Vec<usize> =
        (0..2 * n).map(|i| task::spawn_kernel_thread("hart", hart_recorder, i).unwrap()).collect();
    for t in tids {
        task::join_kernel_thread(t);
    }
    let seen = SEEN_HARTS.load(Ordering::SeqCst).count_ones() as usize;
    if n > 1 {
        check!(seen > 1, "threads only ever ran on one hart");
    } else {
        check!(seen == 1, "expected exactly one hart");
    }
    Ok(())
}

static YIELDS: AtomicUsize = AtomicUsize::new(0);

fn yielder(_: usize) {
    for _ in 0..100 {
        YIELDS.fetch_add(1, Ordering::SeqCst);
        task::yield_now();
    }
}

fn test_yield() -> Result<(), &'static str> {
    YIELDS.store(0, Ordering::SeqCst);
    let a = task::spawn_kernel_thread("y1", yielder, 0).unwrap();
    let b = task::spawn_kernel_thread("y2", yielder, 0).unwrap();
    task::join_kernel_thread(a);
    task::join_kernel_thread(b);
    check!(YIELDS.load(Ordering::SeqCst) == 200, "yielding threads did not finish");
    Ok(())
}

fn noop(_: usize) {}

fn test_many_threads() -> Result<(), &'static str> {
    // Create and reap far more threads than there are slots.
    for _ in 0..10 {
        let tids: Vec<usize> = (0..20).map(|_| task::spawn_kernel_thread("noop", noop, 0).unwrap()).collect();
        for t in tids {
            task::join_kernel_thread(t);
        }
    }
    Ok(())
}

pub static TESTS: &[TestCase] = &[
    TestCase { name: "sched::threads_use_all_harts", func: test_threads_use_all_harts },
    TestCase { name: "sched::yield", func: test_yield },
    TestCase { name: "sched::many_threads", func: test_many_threads },
];
