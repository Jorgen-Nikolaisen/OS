//! Lab 3, tier 2: condition variables.   cargo test --test condvar
mod common;
use common::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use sync::{Condvar, Mutex};

#[test]
fn wait_releases_the_mutex_and_reacquires_it() {
    with_timeout(10, || {
        let pair = Arc::new((Mutex::new(false), Condvar::new()));
        let p2 = pair.clone();
        let waiter = std::thread::spawn(move || {
            let (m, cv) = &*p2;
            let g = cv.wait_while(m.lock(), |ready| !*ready);
            assert!(*g, "woke up without the condition");
            // the mutex is held again: nobody else can have it
            assert!(m.try_lock().is_none(), "wait() returned without re-acquiring the mutex");
        });
        sleep_ms(100);
        let (m, cv) = &*pair;
        // the waiter is inside wait(): the mutex must be free
        let mut g = m.try_lock().expect("the mutex is still held while a thread waits on the condvar");
        *g = true;
        drop(g);
        cv.notify_one();
        waiter.join().unwrap();
    });
}

#[test]
fn notify_one_wakes_a_waiter() {
    with_timeout(20, || {
        let state = Arc::new((Mutex::new(0usize), Condvar::new()));
        let done = Arc::new(AtomicUsize::new(0));
        let mut ts = Vec::new();
        for _ in 0..4 {
            let (s, d) = (state.clone(), done.clone());
            ts.push(std::thread::spawn(move || {
                let (m, cv) = &*s;
                let mut g = cv.wait_while(m.lock(), |tokens| *tokens == 0);
                *g -= 1;
                d.fetch_add(1, Ordering::SeqCst);
            }));
        }
        sleep_ms(100);
        let (m, cv) = &*state;
        for k in 1..=4 {
            *m.lock() += 1;
            cv.notify_one();
            eventually("a waiter took the token", || done.load(Ordering::SeqCst) == k);
        }
        for t in ts {
            t.join().unwrap();
        }
    });
}

#[test]
fn notify_all_wakes_everyone() {
    with_timeout(20, || {
        let state = Arc::new((Mutex::new(false), Condvar::new()));
        let mut ts = Vec::new();
        for _ in 0..6 {
            let s = state.clone();
            ts.push(std::thread::spawn(move || {
                let (m, cv) = &*s;
                let _g = cv.wait_while(m.lock(), |go| !*go);
            }));
        }
        sleep_ms(100);
        let (m, cv) = &*state;
        *m.lock() = true;
        cv.notify_all();
        for t in ts {
            t.join().unwrap(); // hangs if someone was not woken
        }
    });
}

#[test]
fn ping_pong_loses_no_wake_ups() {
    with_timeout(60, || {
        // two threads take turns 20000 times; a single lost wake-up hangs
        let state = Arc::new((Mutex::new(0u64), Condvar::new()));
        let s2 = state.clone();
        let other = std::thread::spawn(move || {
            let (m, cv) = &*s2;
            for i in 0..20_000u64 {
                let mut g = cv.wait_while(m.lock(), |turn| *turn != 2 * i + 1);
                *g += 1;
                cv.notify_all();
            }
        });
        let (m, cv) = &*state;
        for i in 0..20_000u64 {
            let mut g = cv.wait_while(m.lock(), |turn| *turn != 2 * i);
            *g += 1;
            drop(g);
            cv.notify_all();
        }
        other.join().unwrap();
        assert_eq!(*m.lock(), 40_000);
    });
}

#[test]
fn producer_consumer() {
    with_timeout(60, || {
        // OSTEP figure 30.12: a bounded buffer with two condition variables
        struct Buf {
            items: std::collections::VecDeque<u64>,
        }
        let shared = Arc::new((Mutex::new(Buf { items: Default::default() }), Condvar::new(), Condvar::new()));
        let mut producers = Vec::new();
        for p in 0..3u64 {
            let s = shared.clone();
            producers.push(std::thread::spawn(move || {
                let (m, not_empty, not_full) = &*s;
                for i in 0..5_000 {
                    let mut g = not_full.wait_while(m.lock(), |b| b.items.len() >= 4);
                    g.items.push_back(p * 1_000_000 + i);
                    drop(g);
                    not_empty.notify_one();
                }
            }));
        }
        let (m, not_empty, not_full) = &*shared;
        let mut last = [None::<u64>; 3];
        let mut sum = 0u64;
        for _ in 0..15_000 {
            let mut g = not_empty.wait_while(m.lock(), |b| b.items.is_empty());
            let v = g.items.pop_front().unwrap();
            drop(g);
            not_full.notify_one();
            let p = (v / 1_000_000) as usize;
            if let Some(prev) = last[p] {
                assert!(v > prev, "items of one producer out of order");
            }
            last[p] = Some(v);
            sum += v % 1_000_000;
        }
        for t in producers {
            t.join().unwrap();
        }
        assert_eq!(sum, 3 * (4_999 * 5_000 / 2));
    });
}
