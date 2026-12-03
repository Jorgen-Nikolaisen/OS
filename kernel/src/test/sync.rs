//! Tests for kernel locks and sleep/wakeup, using kernel threads that run
//! in parallel on all harts.

use super::TestCase;
use crate::check;
use crate::sync::{SleepLock, SpinLock};
use crate::task;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

const THREADS: usize = 4;
const ROUNDS: usize = 20_000;

static COUNTER: SpinLock<u64> = SpinLock::new("test-counter", 0);

fn spin_worker(_: usize) {
    for _ in 0..ROUNDS {
        let mut c = COUNTER.lock();
        // read-modify-write in two steps, so a broken lock loses updates
        let v = *c;
        core::hint::black_box(&v);
        *c = v + 1;
    }
}

fn test_spinlock_counter() -> Result<(), &'static str> {
    *COUNTER.lock() = 0;
    let tids: Vec<usize> =
        (0..THREADS).map(|i| task::spawn_kernel_thread("spin", spin_worker, i).unwrap()).collect();
    for t in tids {
        task::join_kernel_thread(t);
    }
    check!(*COUNTER.lock() == (THREADS * ROUNDS) as u64, "lost updates: the spinlock is not mutually exclusive");
    Ok(())
}

static SLEEPY: SleepLock<u64> = SleepLock::new("test-sleeplock", 0);
static INSIDE: AtomicUsize = AtomicUsize::new(0);
static OVERLAP: AtomicUsize = AtomicUsize::new(0);

fn sleep_worker(_: usize) {
    for _ in 0..200 {
        let mut g = SLEEPY.lock();
        if INSIDE.fetch_add(1, Ordering::SeqCst) != 0 {
            OVERLAP.fetch_add(1, Ordering::SeqCst);
        }
        let v = *g;
        task::yield_now(); // give others a chance to (wrongly) get in
        *g = v + 1;
        INSIDE.fetch_sub(1, Ordering::SeqCst);
        drop(g);
    }
}

fn test_sleeplock_exclusion() -> Result<(), &'static str> {
    *SLEEPY.lock() = 0;
    OVERLAP.store(0, Ordering::SeqCst);
    let tids: Vec<usize> =
        (0..THREADS).map(|i| task::spawn_kernel_thread("sleepy", sleep_worker, i).unwrap()).collect();
    for t in tids {
        task::join_kernel_thread(t);
    }
    check!(OVERLAP.load(Ordering::SeqCst) == 0, "two threads were inside the sleep lock at once");
    check!(*SLEEPY.lock() == (THREADS * 200) as u64, "lost updates under the sleep lock");
    Ok(())
}

/// Ping-pong: two threads take turns, each waiting for the other with
/// sleep/wakeup. A lost wakeup makes this hang (and the test runner time out).
static TURN: SpinLock<usize> = SpinLock::new("test-turn", 0);
const PINGS: usize = 500;

fn pinger(me: usize) {
    for _ in 0..PINGS {
        let mut t = TURN.lock();
        while *t % 2 != me {
            t = task::sleep(&TURN as *const _ as usize, t);
        }
        *t += 1;
        task::wakeup(&TURN as *const _ as usize);
    }
}

fn test_sleep_wakeup_pingpong() -> Result<(), &'static str> {
    *TURN.lock() = 0;
    let a = task::spawn_kernel_thread("ping", pinger, 0).unwrap();
    let b = task::spawn_kernel_thread("pong", pinger, 1).unwrap();
    task::join_kernel_thread(a);
    task::join_kernel_thread(b);
    check!(*TURN.lock() == 2 * PINGS, "ping-pong did not complete");
    Ok(())
}

fn test_timer_sleep() -> Result<(), &'static str> {
    let t0 = crate::timer::now_us();
    crate::timer::sleep_us(50_000).map_err(|_| "sleep interrupted")?;
    let dt = crate::timer::now_us() - t0;
    check!(dt >= 50_000, "sleep returned too early");
    check!(dt < 1_000_000, "sleep took far too long (are timer interrupts arriving?)");
    Ok(())
}

pub static TESTS: &[TestCase] = &[
    TestCase { name: "sync::spinlock_counter", func: test_spinlock_counter },
    TestCase { name: "sync::sleeplock_exclusion", func: test_sleeplock_exclusion },
    TestCase { name: "sync::sleep_wakeup_pingpong", func: test_sleep_wakeup_pingpong },
    TestCase { name: "sync::timer_sleep", func: test_timer_sleep },
];
