//! Lab 3, tier 1: TicketLock.   cargo test --test ticket
mod common;
use common::*;
use std::sync::{Arc, Mutex as StdMutex};
use sync::TicketLock;

#[test]
fn mutual_exclusion() {
    with_timeout(60, || {
        let lock = TicketLock::new(0u64);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    for _ in 0..10_000 {
                        slow_increment(&mut lock.lock());
                    }
                });
            }
        });
        assert_eq!(lock.into_inner(), 40_000, "updates were lost: the lock let two threads in");
    });
}

#[test]
fn first_come_first_served() {
    with_timeout(20, || {
        let lock = Arc::new(TicketLock::new(()));
        let order = Arc::new(StdMutex::new(Vec::new()));
        let g = lock.lock();
        let mut threads = Vec::new();
        for id in 1..=5 {
            let (l, o) = (lock.clone(), order.clone());
            threads.push(std::thread::spawn(move || {
                let _g = l.lock();
                o.lock().unwrap().push(id);
            }));
            // wait until thread `id` has taken its ticket before starting the next
            let want = id + 1;
            eventually("the thread queued up", || lock.queue_len() == want);
        }
        drop(g);
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(*order.lock().unwrap(), vec![1, 2, 3, 4, 5], "threads did not get the lock in arrival order");
    });
}

#[test]
fn try_lock_takes_no_ticket_it_cannot_use() {
    with_timeout(10, || {
        let lock = TicketLock::new(0);
        {
            let _g = lock.lock();
            for _ in 0..100 {
                assert!(lock.try_lock().is_none(), "try_lock of a held lock must fail");
            }
            assert_eq!(lock.queue_len(), 1, "failed try_locks must not queue up");
        }
        let g = lock.try_lock();
        assert!(g.is_some(), "try_lock of a free lock must succeed");
        drop(g);
        let _g = lock.lock(); // hangs if a failed try_lock left an unused ticket
    });
}

#[test]
fn counters_wrap_around() {
    with_timeout(10, || {
        let lock = TicketLock::new_at(u32::MAX - 3, 0u32);
        for _ in 0..10 {
            *lock.lock() += 1;
            assert!(lock.try_lock().map(|mut g| *g += 1).is_some());
        }
        assert_eq!(lock.queue_len(), 0);
        assert_eq!(lock.into_inner(), 20);
    });
}
