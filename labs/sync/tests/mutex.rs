//! Lab 3, tier 2: the futex-based Mutex.   cargo test --test mutex
mod common;
use common::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use sync::os::futex_calls;
use sync::Mutex;

#[test]
fn mutual_exclusion() {
    with_timeout(60, || {
        let m = Mutex::new(0u64);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..20_000 {
                        slow_increment(&mut m.lock());
                    }
                });
            }
        });
        assert_eq!(m.into_inner(), 160_000, "updates were lost: the mutex let two threads in");
    });
}

#[test]
fn uncontended_lock_makes_no_system_calls() {
    with_timeout(10, || {
        let m = Mutex::new(0);
        let before = futex_calls();
        for _ in 0..1000 {
            *m.lock() += 1;
            let g = m.try_lock();
            assert!(g.is_some());
        }
        let after = futex_calls();
        assert_eq!(after, before, "lock/unlock without contention called futex_wait/futex_wake ({:?} -> {:?})", before, after);
    });
}

#[test]
fn waiters_sleep_and_get_woken() {
    with_timeout(10, || {
        let m = Arc::new(Mutex::new(0));
        let held = Arc::new(AtomicBool::new(false));
        let (m2, h2) = (m.clone(), held.clone());
        let holder = std::thread::spawn(move || {
            let mut g = m2.lock();
            h2.store(true, Ordering::SeqCst);
            sleep_ms(300);
            *g = 1;
            drop(g);
            futex_calls().1
        });
        eventually("the holder has the lock", || held.load(Ordering::SeqCst));
        assert!(m.try_lock().is_none(), "try_lock succeeded while another thread holds the mutex");
        let waits_before = futex_calls().0;
        let g = m.lock();
        assert_eq!(*g, 1, "lock() returned before the holder released the mutex");
        drop(g);
        let waits = futex_calls().0 - waits_before;
        let wakes = holder.join().unwrap();
        assert!(waits >= 1, "a thread waiting 300 ms for the mutex never slept in futex_wait (it spins)");
        assert!(waits < 50, "the waiter called futex_wait {} times in 300 ms", waits);
        assert!(wakes >= 1, "unlocking a mutex someone waits for must call futex_wake");
    });
}

#[test]
fn no_lost_wake_ups_under_contention() {
    with_timeout(60, || {
        let m = Mutex::new(0u64);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for i in 0..30_000 {
                        let mut g = m.lock();
                        *g += 1;
                        if i % 1000 == 0 {
                            std::thread::yield_now(); // be preempted while holding it, sometimes
                        }
                    }
                });
            }
        });
        assert_eq!(m.into_inner(), 240_000);
    });
}

#[test]
fn guard_gives_access() {
    let mut m = Mutex::new(vec![1, 2]);
    m.lock().push(3);
    m.get_mut().push(4);
    assert_eq!(*m.lock(), vec![1, 2, 3, 4]);
}
