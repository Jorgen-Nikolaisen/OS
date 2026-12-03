//! Lab 3, tier 3: readers-writer lock.   cargo test --test rwlock
mod common;
use common::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier as StdBarrier, Mutex as StdMutex};
use sync::RwLock;

#[test]
fn readers_share_the_lock() {
    with_timeout(10, || {
        // 4 readers meet at a barrier while holding the read lock: if
        // readers excluded each other, they would never all get there.
        let rw = Arc::new(RwLock::new(5));
        let meet = Arc::new(StdBarrier::new(4));
        let ts: Vec<_> = (0..4)
            .map(|_| {
                let (rw, meet) = (rw.clone(), meet.clone());
                std::thread::spawn(move || {
                    let g = rw.read();
                    meet.wait();
                    *g
                })
            })
            .collect();
        for t in ts {
            assert_eq!(t.join().unwrap(), 5);
        }
    });
}

#[test]
fn writer_is_exclusive() {
    with_timeout(10, || {
        let rw = RwLock::new(0);
        {
            let mut w = rw.write();
            *w = 1;
            assert!(rw.try_read().is_none(), "try_read succeeded while a writer holds the lock");
            assert!(rw.try_write().is_none(), "try_write succeeded while a writer holds the lock");
        }
        {
            let r = rw.read();
            assert_eq!(*r, 1);
            assert!(rw.try_write().is_none(), "try_write succeeded while a reader holds the lock");
            assert!(rw.try_read().is_some(), "a second reader should get in");
        }
        assert!(rw.try_write().is_some(), "the lock should be free again");
    });
}

#[test]
fn writers_are_preferred() {
    with_timeout(10, || {
        let rw = Arc::new(RwLock::new(()));
        let log = Arc::new(StdMutex::new(Vec::new()));
        let r1 = rw.read();
        // a writer arrives and must wait for r1
        let (rw2, log2) = (rw.clone(), log.clone());
        let w = std::thread::spawn(move || {
            let _g = rw2.write();
            log2.lock().unwrap().push("writer");
            sleep_ms(50);
        });
        sleep_ms(100);
        assert!(rw.try_read().is_none(), "a new reader got in although a writer is waiting (writer starvation)");
        // a reader arriving now must also wait until the writer is done
        let (rw3, log3) = (rw.clone(), log.clone());
        let r2 = std::thread::spawn(move || {
            let _g = rw3.read();
            log3.lock().unwrap().push("reader");
        });
        sleep_ms(100);
        assert!(log.lock().unwrap().is_empty(), "someone got in while the first reader still holds the lock");
        drop(r1);
        w.join().unwrap();
        r2.join().unwrap();
        assert_eq!(*log.lock().unwrap(), vec!["writer", "reader"]);
    });
}

#[test]
fn writer_release_lets_all_readers_in() {
    with_timeout(10, || {
        let rw = Arc::new(RwLock::new(0));
        let w = rw.write();
        let started = Arc::new(StdBarrier::new(5));
        let ts: Vec<_> = (0..4)
            .map(|_| {
                let (rw, st) = (rw.clone(), started.clone());
                std::thread::spawn(move || {
                    st.wait();
                    *rw.read()
                })
            })
            .collect();
        started.wait();
        sleep_ms(50);
        drop(w);
        for t in ts {
            assert_eq!(t.join().unwrap(), 0);
        }
    });
}

#[test]
fn readers_never_see_half_a_write() {
    with_timeout(60, || {
        let rw = RwLock::new((0u64, 0u64));
        let stop = AtomicBool::new(false);
        std::thread::scope(|s| {
            for _ in 0..2 {
                s.spawn(|| {
                    for _ in 0..3000 {
                        let mut g = rw.write();
                        g.0 += 1;
                        for _ in 0..50 {
                            std::hint::spin_loop();
                        }
                        g.1 += 1;
                    }
                });
            }
            for _ in 0..3 {
                s.spawn(|| {
                    while !stop.load(Ordering::Relaxed) {
                        let g = rw.read();
                        assert_eq!(g.0, g.1, "a reader saw a half-done write");
                    }
                });
            }
            // the readers stop once the writers are done
            s.spawn(|| loop {
                if rw.read().0 == 6000 {
                    stop.store(true, Ordering::Relaxed);
                    break;
                }
                sleep_ms(1);
            });
        });
        assert_eq!(rw.into_inner(), (6000, 6000));
    });
}
