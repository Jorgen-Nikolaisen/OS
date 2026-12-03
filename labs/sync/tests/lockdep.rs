//! Lab 3, tier 4: the lock-order checker.   cargo test --test lockdep
mod common;
use common::*;
use sync::lockdep::{CheckedMutex, LockDep, Report};

fn dep() -> &'static LockDep {
    Box::leak(Box::new(LockDep::new()))
}

fn in_thread(f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(f).join().unwrap();
}

/// Is `got` the cycle `want` (in this direction, starting anywhere)?
fn is_rotation(got: &[&str], want: &[&str]) -> bool {
    got.len() == want.len() && (0..want.len()).any(|k| (0..want.len()).all(|i| got[i] == want[(i + k) % want.len()]))
}

fn cycles(d: &LockDep) -> Vec<Vec<&'static str>> {
    d.reports()
        .into_iter()
        .filter_map(|r| match r {
            Report::Cycle(c) => Some(c),
            _ => None,
        })
        .collect()
}

#[test]
fn consistent_order_is_fine() {
    with_timeout(20, || {
        let d = dep();
        let a: &'static _ = Box::leak(Box::new(CheckedMutex::new(d, "A", 0)));
        let b: &'static _ = Box::leak(Box::new(CheckedMutex::new(d, "B", 0)));
        let c: &'static _ = Box::leak(Box::new(CheckedMutex::new(d, "C", 0)));
        let ts: Vec<_> = (0..4)
            .map(|i| {
                std::thread::spawn(move || {
                    for _ in 0..200 {
                        let _ga = a.lock();
                        if i % 2 == 0 {
                            let _gb = b.lock();
                            let _gc = c.lock();
                        } else {
                            let _gc = c.lock();
                        }
                    }
                    let _gb = b.lock();
                    let _gc = c.lock();
                })
            })
            .collect();
        for t in ts {
            t.join().unwrap();
        }
        assert_eq!(d.reports(), vec![], "false alarm: every thread takes A, B, C in the same order");
    });
}

#[test]
fn inverted_order_is_reported_before_it_deadlocks() {
    with_timeout(20, || {
        let d = dep();
        let a: &'static _ = Box::leak(Box::new(CheckedMutex::new(d, "A", 0)));
        let b: &'static _ = Box::leak(Box::new(CheckedMutex::new(d, "B", 0)));
        in_thread(move || {
            let _ga = a.lock();
            let _gb = b.lock();
        });
        assert_eq!(d.reports(), vec![]);
        // later, another thread takes them the other way round: no deadlock
        // happens in this run, but it could
        in_thread(move || {
            let _gb = b.lock();
            let _ga = a.lock();
        });
        let cs = cycles(d);
        assert_eq!(cs.len(), 1, "expected one cycle report, got {:?}", d.reports());
        assert!(is_rotation(&cs[0], &["A", "B"]), "wrong cycle {:?}", cs[0]);
        let text = format!("{}", d.reports()[0]);
        assert!(text.contains("A -> B -> A") || text.contains("B -> A -> B"), "{}", text);
        // the same inversion again is not reported twice
        in_thread(move || {
            let _gb = b.lock();
            let _ga = a.lock();
        });
        assert_eq!(d.reports().len(), 1, "the same problem was reported again: {:?}", d.reports());
    });
}

#[test]
fn three_lock_cycle() {
    with_timeout(20, || {
        let d = dep();
        let a: &'static _ = Box::leak(Box::new(CheckedMutex::new(d, "A", ())));
        let b: &'static _ = Box::leak(Box::new(CheckedMutex::new(d, "B", ())));
        let c: &'static _ = Box::leak(Box::new(CheckedMutex::new(d, "C", ())));
        in_thread(move || {
            let _x = a.lock();
            let _y = b.lock();
        });
        in_thread(move || {
            let _x = b.lock();
            let _y = c.lock();
        });
        assert_eq!(d.reports(), vec![], "A->B and B->C alone are fine");
        in_thread(move || {
            let _x = c.lock();
            let _y = a.lock();
        });
        let cs = cycles(d);
        assert_eq!(cs.len(), 1, "expected one cycle, got {:?}", d.reports());
        assert!(is_rotation(&cs[0], &["A", "B", "C"]), "the cycle is A -> B -> C -> A, got {:?}", cs[0]);
    });
}

#[test]
fn recursive_locking_is_reported() {
    with_timeout(20, || {
        let d = dep();
        let class = d.register("inode");
        let i1: &'static _ = Box::leak(Box::new(CheckedMutex::with_class(d, class, 1)));
        let i2: &'static _ = Box::leak(Box::new(CheckedMutex::with_class(d, class, 2)));
        in_thread(move || {
            let _x = i1.lock();
            let _y = i2.lock(); // two locks of one class: lockdep cannot tell them apart
        });
        assert_eq!(d.reports(), vec![Report::Recursive("inode")]);
    });
}

#[test]
fn release_order_does_not_matter() {
    with_timeout(20, || {
        let d = dep();
        let a: &'static _ = Box::leak(Box::new(CheckedMutex::new(d, "A", ())));
        let b: &'static _ = Box::leak(Box::new(CheckedMutex::new(d, "B", ())));
        in_thread(move || {
            let ga = a.lock();
            let gb = b.lock();
            drop(ga); // release A first: we now hold only B
            let _ga = a.lock(); // B held while taking A: an inversion of A -> B
            drop(gb);
        });
        let r = d.reports();
        assert!(!r.contains(&Report::Recursive("A")), "A was released, re-taking it is not recursive: {:?}", r);
        let cs = cycles(d);
        assert_eq!(cs.len(), 1, "taking A while holding B after A -> B is an inversion: {:?}", r);
    });
}

#[test]
fn threads_are_tracked_separately() {
    with_timeout(20, || {
        let d = dep();
        let a: &'static _ = Box::leak(Box::new(CheckedMutex::new(d, "A", ())));
        let b: &'static _ = Box::leak(Box::new(CheckedMutex::new(d, "B", ())));
        let start = std::sync::Arc::new(std::sync::Barrier::new(2));
        let done = std::sync::Arc::new(std::sync::Barrier::new(2));
        let (s1, d1) = (start.clone(), done.clone());
        // thread 1 holds A while thread 2 takes B: no A -> B edge
        let t = std::thread::spawn(move || {
            let _ga = a.lock();
            s1.wait();
            d1.wait();
        });
        start.wait();
        in_thread(move || {
            let _gb = b.lock();
        });
        done.wait();
        t.join().unwrap();
        // B -> A is therefore not an inversion
        in_thread(move || {
            let _gb = b.lock();
            let _ga = a.lock();
        });
        assert_eq!(d.reports(), vec![], "another thread's locks were counted as held");
    });
}
