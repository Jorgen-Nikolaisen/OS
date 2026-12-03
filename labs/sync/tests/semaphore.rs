//! Lab 3, tier 3: semaphores.   cargo test --test semaphore
mod common;
use common::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use sync::Semaphore;

#[test]
fn counts_permits() {
    with_timeout(10, || {
        let s = Semaphore::new(3);
        assert!(s.try_acquire() && s.try_acquire() && s.try_acquire(), "3 permits, 3 acquires");
        assert!(!s.try_acquire(), "no permits left: try_acquire must fail");
        s.release();
        assert_eq!(s.available(), 1);
        assert!(s.try_acquire());
        s.acquire_release_balance_check();
    });
}

trait Check {
    fn acquire_release_balance_check(&self);
}
impl Check for Semaphore {
    fn acquire_release_balance_check(&self) {
        for _ in 0..10 {
            self.release();
        }
        for _ in 0..10 {
            self.acquire();
        }
        assert_eq!(self.available(), 0);
    }
}

#[test]
fn acquire_waits_for_release() {
    with_timeout(10, || {
        let s = Arc::new(Semaphore::new(0));
        let done = Arc::new(AtomicBool::new(false));
        let (s2, d2) = (s.clone(), done.clone());
        let t = std::thread::spawn(move || {
            s2.acquire();
            d2.store(true, Ordering::SeqCst);
        });
        sleep_ms(150);
        assert!(!done.load(Ordering::SeqCst), "acquire() returned although there was no permit");
        s.release();
        t.join().unwrap();
        assert!(done.load(Ordering::SeqCst));
        assert_eq!(s.available(), 0);
    });
}

#[test]
fn limits_concurrency() {
    with_timeout(60, || {
        let s = Semaphore::new(3);
        let inside = AtomicUsize::new(0);
        let max = AtomicUsize::new(0);
        std::thread::scope(|sc| {
            for _ in 0..8 {
                sc.spawn(|| {
                    for _ in 0..300 {
                        s.acquire();
                        let n = inside.fetch_add(1, Ordering::SeqCst) + 1;
                        max.fetch_max(n, Ordering::SeqCst);
                        for _ in 0..200 {
                            std::hint::spin_loop();
                        }
                        inside.fetch_sub(1, Ordering::SeqCst);
                        s.release();
                    }
                });
            }
        });
        let m = max.load(Ordering::SeqCst);
        assert!(m <= 3, "{} threads were inside at once with 3 permits", m);
        assert!(m >= 2, "never more than {} thread inside: permits are not shared", m);
        assert_eq!(s.available(), 3);
    });
}

#[test]
fn signalling_between_threads() {
    with_timeout(30, || {
        // two semaphores make two threads strictly alternate
        let ping = Arc::new(Semaphore::new(1));
        let pong = Arc::new(Semaphore::new(0));
        let log = Arc::new(sync::Mutex::new(Vec::new()));
        let (pi, po, l) = (ping.clone(), pong.clone(), log.clone());
        let t = std::thread::spawn(move || {
            for _ in 0..2000 {
                po.acquire();
                l.lock().push('b');
                pi.release();
            }
        });
        for _ in 0..2000 {
            ping.acquire();
            log.lock().push('a');
            pong.release();
        }
        t.join().unwrap();
        let v = log.lock();
        assert!(v.chunks(2).all(|c| c == ['a', 'b']), "threads did not alternate");
    });
}

#[test]
fn woken_waiter_rechecks_the_count() {
    with_timeout(30, || {
        // A waiter is woken by release(), but before it runs another thread
        // grabs the permit ("barging"). The waiter must then wait again,
        // not proceed without a permit (`while`, not `if`, around wait).
        let mut barged = 0;
        for _ in 0..20 {
            let s = Arc::new(Semaphore::new(0));
            let done = Arc::new(AtomicBool::new(false));
            let (s2, d2) = (s.clone(), done.clone());
            let w = std::thread::spawn(move || {
                s2.acquire();
                d2.store(true, Ordering::SeqCst);
            });
            sleep_ms(20); // the waiter is asleep in acquire()
            s.release();
            if s.try_acquire() {
                barged += 1;
                sleep_ms(50);
                assert!(!done.load(Ordering::SeqCst), "a woken waiter took a permit that was already gone");
                s.release(); // now it really gets one
            }
            w.join().unwrap();
            assert!(done.load(Ordering::SeqCst));
            if barged >= 3 {
                break;
            }
        }
        assert!(barged > 0, "could not provoke the race (try again)");
    });
}
