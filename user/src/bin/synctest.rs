//! synctest: Lab 3 tests that run on the real kernel, with threads on
//! several harts.
//!
//! ```text
//! make run CPUS=4 CMD="synctest spin ticket"            tier 1
//! make run CPUS=4 CMD="synctest mutex condvar"          tier 2
//! make run CPUS=4 CMD="synctest semaphore rwlock barrier channel"   tier 3
//! make run CPUS=4 CMD="synctest lockdep"                tier 4
//! ```
//!
//! The same primitives are tested much more thoroughly on your machine
//! (`cargo test` in labs/sync); these tests check that they also work with
//! Niko OS futexes and real parallelism.
#![no_std]
#![no_main]

use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use user_lib::prelude::*;
use user_lib::process::*;
use user_lib::sync::*;
use user_lib::test::{self, TestResult};
use user_lib::thread;

extern crate alloc;

/// Run `f(0..n)` on `n` threads and wait for them.
fn run_threads<F: Fn(usize) + Send + Sync + 'static>(n: usize, f: F) -> TestResult {
    let f = Arc::new(f);
    let mut hs = Vec::new();
    for i in 0..n {
        let f = f.clone();
        hs.push(try_or!(thread::spawn(move || f(i)), "thread spawn"));
    }
    for h in hs {
        try_or!(h.join(), "join");
    }
    Ok(())
}

fn slow_increment(x: &mut u64) {
    let v = *x;
    for _ in 0..20 {
        core::hint::black_box(v);
    }
    *x = v + 1;
}

/// Timer ticks charged to thread `tid` so far.
fn ticks_of(tid: usize) -> u64 {
    getprocs().iter().find(|r| r.tid as usize == tid).map(|r| r.ticks).unwrap_or(0)
}

// --- tier 1 ---------------------------------------------------------------

fn spin_counter() -> TestResult {
    let lock = Arc::new(SpinLock::new(0u64));
    let l = lock.clone();
    run_threads(4, move |_| {
        for _ in 0..20_000 {
            slow_increment(&mut l.lock());
        }
    })?;
    let n = *lock.lock();
    ensure!(n == 80_000, "lost updates: counter is {} instead of 80000", n);
    Ok(())
}

fn ticket_counter() -> TestResult {
    let lock = Arc::new(TicketLock::new(0u64));
    let l = lock.clone();
    run_threads(4, move |_| {
        for _ in 0..10_000 {
            slow_increment(&mut l.lock());
        }
    })?;
    let n = *lock.lock();
    ensure!(n == 40_000, "lost updates: counter is {} instead of 40000", n);
    Ok(())
}

// --- tier 2 ---------------------------------------------------------------

fn mutex_counter() -> TestResult {
    let m = Arc::new(Mutex::new(0u64));
    let m2 = m.clone();
    run_threads(4, move |_| {
        for _ in 0..20_000 {
            slow_increment(&mut m2.lock());
        }
    })?;
    let n = *m.lock();
    ensure!(n == 80_000, "lost updates: counter is {} instead of 80000", n);
    Ok(())
}

fn mutex_waiter_sleeps() -> TestResult {
    let m = Arc::new(Mutex::new(0));
    let held = Arc::new(AtomicBool::new(false));
    let (m2, h2) = (m.clone(), held.clone());
    let holder = try_or!(
        thread::spawn(move || {
            let mut g = m2.lock();
            h2.store(true, Ordering::SeqCst);
            let _ = sleep_ms(300);
            *g = 1;
        }),
        "spawn"
    );
    while !held.load(Ordering::SeqCst) {
        yield_now();
    }
    let waiter_tid = Arc::new(AtomicUsize::new(0));
    let wt = waiter_tid.clone();
    let m3 = m.clone();
    let waiter = try_or!(
        thread::spawn(move || {
            wt.store(gettid(), Ordering::SeqCst);
            *m3.lock()
        }),
        "spawn"
    );
    let _ = sleep_ms(200);
    let ticks = ticks_of(waiter_tid.load(Ordering::SeqCst));
    let v = try_or!(waiter.join(), "join");
    try_or!(holder.join(), "join");
    ensure!(v == 1, "the waiter got the mutex before the holder released it");
    ensure!(ticks < 5, "the waiter used {} timer ticks while waiting 200 ms: it spins instead of sleeping", ticks);
    Ok(())
}

fn condvar_ping_pong() -> TestResult {
    let st = Arc::new((Mutex::new(0u64), Condvar::new()));
    let s2 = st.clone();
    let other = try_or!(
        thread::spawn(move || {
            let (m, cv) = &*s2;
            for i in 0..3000u64 {
                let mut g = cv.wait_while(m.lock(), |t| *t != 2 * i + 1);
                *g += 1;
                cv.notify_all();
            }
        }),
        "spawn"
    );
    let (m, cv) = &*st;
    for i in 0..3000u64 {
        let mut g = cv.wait_while(m.lock(), |t| *t != 2 * i);
        *g += 1;
        drop(g);
        cv.notify_all();
    }
    try_or!(other.join(), "join");
    ensure!(*m.lock() == 6000, "wrong final turn");
    Ok(())
}

fn condvar_producer_consumer() -> TestResult {
    let st = Arc::new((Mutex::new(Vec::<u64>::new()), Condvar::new(), Condvar::new()));
    let s2 = st.clone();
    run_threads(3, move |p| {
        let (m, not_empty, not_full) = &*s2;
        if p == 0 {
            // consumer
            let mut sum = 0;
            for _ in 0..2 * 3000 {
                let mut g = not_empty.wait_while(m.lock(), |q| q.is_empty());
                sum += g.remove(0);
                drop(g);
                not_full.notify_all();
            }
            assert!(sum == 2 * (2999 * 3000 / 2), "consumer got the wrong items");
        } else {
            for i in 0..3000 {
                let mut g = not_full.wait_while(m.lock(), |q| q.len() >= 4);
                g.push(i);
                drop(g);
                not_empty.notify_one();
            }
        }
    })
}

// --- tier 3 ---------------------------------------------------------------

fn semaphore_limits() -> TestResult {
    let s = Arc::new(Semaphore::new(2));
    let inside = Arc::new(AtomicUsize::new(0));
    let max = Arc::new(AtomicUsize::new(0));
    let (s2, i2, m2) = (s.clone(), inside.clone(), max.clone());
    run_threads(4, move |_| {
        for _ in 0..500 {
            s2.acquire();
            let n = i2.fetch_add(1, Ordering::SeqCst) + 1;
            m2.fetch_max(n, Ordering::SeqCst);
            for _ in 0..100 {
                core::hint::spin_loop();
            }
            i2.fetch_sub(1, Ordering::SeqCst);
            s2.release();
        }
    })?;
    let m = max.load(Ordering::SeqCst);
    ensure!(m <= 2, "{} threads inside with 2 permits", m);
    ensure!(s.available() == 2, "permits lost or gained: {}", s.available());
    Ok(())
}

fn rwlock_readers_share() -> TestResult {
    let rw = Arc::new(RwLock::new(7));
    let meet = Arc::new(AtomicUsize::new(0));
    let (rw2, meet2) = (rw.clone(), meet.clone());
    let ok = Arc::new(AtomicBool::new(true));
    let ok2 = ok.clone();
    run_threads(3, move |_| {
        let g = rw2.read();
        meet2.fetch_add(1, Ordering::SeqCst);
        // all three readers must get here together
        let t0 = time_us();
        while meet2.load(Ordering::SeqCst) < 3 {
            if time_us() - t0 > 3_000_000 {
                ok2.store(false, Ordering::SeqCst);
                break;
            }
            yield_now();
        }
        assert!(*g == 7);
    })?;
    ensure!(ok.load(Ordering::SeqCst), "readers did not hold the lock at the same time");
    let mut w = rw.write();
    *w = 8;
    ensure!(rw.try_read().is_none(), "a reader got in while a writer holds the lock");
    Ok(())
}

fn rwlock_consistency() -> TestResult {
    let rw = Arc::new(RwLock::new((0u64, 0u64)));
    let rw2 = rw.clone();
    let bad = Arc::new(AtomicBool::new(false));
    let bad2 = bad.clone();
    run_threads(4, move |i| {
        for _ in 0..2000 {
            if i < 2 {
                let mut g = rw2.write();
                g.0 += 1;
                for _ in 0..30 {
                    core::hint::spin_loop();
                }
                g.1 += 1;
            } else {
                let g = rw2.read();
                if g.0 != g.1 {
                    bad2.store(true, Ordering::SeqCst);
                }
            }
        }
    })?;
    ensure!(!bad.load(Ordering::SeqCst), "a reader saw a half-done write");
    let g = rw.read();
    ensure!(*g == (4000, 4000), "lost writes: {:?}", *g);
    Ok(())
}

fn barrier_rounds() -> TestResult {
    const N: usize = 4;
    const ROUNDS: usize = 300;
    let b = Arc::new(Barrier::new(N));
    let arrived = Arc::new((0..ROUNDS).map(|_| AtomicUsize::new(0)).collect::<Vec<_>>());
    let leaders = Arc::new(AtomicUsize::new(0));
    let bad = Arc::new(AtomicBool::new(false));
    let (b2, a2, l2, bad2) = (b.clone(), arrived.clone(), leaders.clone(), bad.clone());
    run_threads(N, move |_| {
        for r in 0..ROUNDS {
            a2[r].fetch_add(1, Ordering::SeqCst);
            if b2.wait() {
                l2.fetch_add(1, Ordering::SeqCst);
            }
            if a2[r].load(Ordering::SeqCst) != N {
                bad2.store(true, Ordering::SeqCst);
            }
        }
    })?;
    ensure!(!bad.load(Ordering::SeqCst), "a thread left the barrier before everyone arrived");
    ensure!(leaders.load(Ordering::SeqCst) == ROUNDS, "{} leaders in {} rounds", leaders.load(Ordering::SeqCst), ROUNDS);
    Ok(())
}

fn channel_pipeline() -> TestResult {
    // producer -> squarer -> summer, connected by small channels
    let (tx1, rx1) = channel::<u64>(2);
    let (tx2, rx2) = channel::<u64>(3);
    let p = try_or!(
        thread::spawn(move || {
            for i in 1..=2000u64 {
                tx1.send(i).unwrap();
            }
        }),
        "spawn"
    );
    let q = try_or!(
        thread::spawn(move || {
            for v in &rx1 {
                if tx2.send(v * v).is_err() {
                    break;
                }
            }
        }),
        "spawn"
    );
    let mut sum = 0u64;
    let mut count = 0;
    for v in &rx2 {
        sum += v;
        count += 1;
    }
    try_or!(p.join(), "join");
    try_or!(q.join(), "join");
    ensure!(count == 2000, "received {} items instead of 2000", count);
    ensure!(sum == 2000 * 2001 * 4001 / 6, "wrong sum {}", sum);
    Ok(())
}

// --- tier 4 ---------------------------------------------------------------

static DEP: LockDep = LockDep::new();

fn lockdep_inversion() -> TestResult {
    let a = Arc::new(CheckedMutex::new(&DEP, "A", 0));
    let b = Arc::new(CheckedMutex::new(&DEP, "B", 0));
    let (a2, b2) = (a.clone(), b.clone());
    let t = try_or!(
        thread::spawn(move || {
            let _x = a2.lock();
            let _y = b2.lock();
        }),
        "spawn"
    );
    try_or!(t.join(), "join");
    ensure!(DEP.reports().is_empty(), "false alarm: {:?}", DEP.reports());
    {
        let _y = b.lock();
        let _x = a.lock();
    }
    let r = DEP.reports();
    ensure!(r.len() == 1, "expected one report, got {:?}", r);
    let text = format!("{}", r[0]);
    ensure!(text.contains("cycle"), "expected a lock order cycle, got: {}", text);
    println!("lockdep says: {}", text);
    Ok(())
}

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    test::run(
        "synctest",
        tests![
            spin_counter,
            ticket_counter,
            mutex_counter,
            mutex_waiter_sleeps,
            condvar_ping_pong,
            condvar_producer_consumer,
            semaphore_limits,
            rwlock_readers_share,
            rwlock_consistency,
            barrier_rounds,
            channel_pipeline,
            lockdep_inversion,
        ],
        &args[1..],
    )
}
