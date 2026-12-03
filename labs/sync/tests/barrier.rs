//! Lab 3, tier 3: barriers.   cargo test --test barrier
mod common;
use common::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use sync::Barrier;

#[test]
fn nobody_passes_until_all_arrive() {
    with_timeout(10, || {
        let b = Arc::new(Barrier::new(4));
        let passed = Arc::new(AtomicUsize::new(0));
        let ts: Vec<_> = (0..3)
            .map(|_| {
                let (b, p) = (b.clone(), passed.clone());
                std::thread::spawn(move || {
                    b.wait();
                    p.fetch_add(1, Ordering::SeqCst);
                })
            })
            .collect();
        sleep_ms(150);
        assert_eq!(passed.load(Ordering::SeqCst), 0, "threads passed the barrier before all 4 arrived");
        b.wait();
        for t in ts {
            t.join().unwrap();
        }
        assert_eq!(passed.load(Ordering::SeqCst), 3);
    });
}

#[test]
fn one_leader_per_round() {
    with_timeout(30, || {
        const N: usize = 5;
        const ROUNDS: usize = 300;
        let b = Barrier::new(N);
        let leaders: Vec<AtomicUsize> = (0..ROUNDS).map(|_| AtomicUsize::new(0)).collect();
        std::thread::scope(|s| {
            for _ in 0..N {
                s.spawn(|| {
                    for r in 0..ROUNDS {
                        if b.wait() {
                            leaders[r].fetch_add(1, Ordering::SeqCst);
                        }
                    }
                });
            }
        });
        for (r, l) in leaders.iter().enumerate() {
            assert_eq!(l.load(Ordering::SeqCst), 1, "round {} had {} leaders", r, l.load(Ordering::SeqCst));
        }
    });
}

#[test]
fn reusable_without_overtaking() {
    with_timeout(60, || {
        // Before each wait, a thread counts itself in for round r. After the
        // wait, everyone must have been counted in for round r. A barrier
        // that lets a thread out early, or mixes up rounds, fails this.
        const N: usize = 4;
        const ROUNDS: usize = 2000;
        let b = Barrier::new(N);
        let arrived: Vec<AtomicUsize> = (0..ROUNDS).map(|_| AtomicUsize::new(0)).collect();
        std::thread::scope(|s| {
            for _ in 0..N {
                s.spawn(|| {
                    for r in 0..ROUNDS {
                        arrived[r].fetch_add(1, Ordering::SeqCst);
                        b.wait();
                        let n = arrived[r].load(Ordering::SeqCst);
                        assert_eq!(n, N, "left round {} when only {} of {} threads had arrived", r, n, N);
                    }
                });
            }
        });
    });
}

#[test]
fn barrier_of_one() {
    with_timeout(10, || {
        let b = Barrier::new(1);
        for _ in 0..10 {
            assert!(b.wait(), "the only thread is always the leader");
        }
    });
}
