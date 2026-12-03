//! Lab 3, tier 1: SpinLock.   cargo test --test spin
mod common;
use common::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;
use sync::SpinLock;

#[test]
fn mutual_exclusion() {
    with_timeout(60, || {
        let lock = SpinLock::new(0u64);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..20_000 {
                        slow_increment(&mut lock.lock());
                    }
                });
            }
        });
        assert_eq!(lock.into_inner(), 160_000, "updates were lost: the lock let two threads in");
    });
}

#[test]
fn try_lock_respects_the_holder() {
    with_timeout(10, || {
        let lock = SpinLock::new(1);
        let g = lock.try_lock().expect("try_lock of a free lock must succeed");
        assert!(lock.is_locked());
        assert!(lock.try_lock().is_none(), "try_lock of a held lock must fail");
        drop(g);
        assert!(!lock.is_locked(), "dropping the guard must release the lock");
        assert!(lock.try_lock().is_some(), "try_lock after release must succeed");
        let _a = lock.lock();
        assert!(lock.try_lock().is_none());
    });
}

#[test]
fn lock_waits_for_the_holder() {
    with_timeout(10, || {
        let lock = Arc::new(SpinLock::new(0));
        let held = Arc::new(AtomicBool::new(false));
        let (l, h) = (lock.clone(), held.clone());
        let t = std::thread::spawn(move || {
            let mut g = l.lock();
            h.store(true, Ordering::SeqCst);
            sleep_ms(150);
            *g = 42;
        });
        eventually("the other thread holds the lock", || held.load(Ordering::SeqCst));
        assert!(lock.try_lock().is_none(), "try_lock succeeded while another thread holds the lock");
        let t0 = Instant::now();
        let g = lock.lock();
        assert_eq!(*g, 42, "lock() returned before the holder released the lock");
        assert!(t0.elapsed().as_millis() >= 50);
        drop(g);
        t.join().unwrap();
    });
}

#[test]
fn many_short_sections() {
    with_timeout(60, || {
        let lock = SpinLock::new(Vec::new());
        std::thread::scope(|s| {
            for i in 0..4 {
                let lock = &lock;
                s.spawn(move || {
                    for k in 0..5_000 {
                        lock.lock().push(i * 100_000 + k);
                    }
                });
            }
        });
        let mut v = lock.into_inner();
        assert_eq!(v.len(), 20_000);
        v.sort();
        v.dedup();
        assert_eq!(v.len(), 20_000, "corrupted vector");
    });
}
