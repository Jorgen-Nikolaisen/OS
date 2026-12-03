//! Helpers shared by the Lab 3 tests.
#![allow(dead_code)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Run `f` in its own thread and fail if it does not finish within `secs`
/// seconds - the symptom of a deadlock or a lost wake-up.
pub fn with_timeout<F: FnOnce() + Send + 'static>(secs: u64, f: F) {
    let (tx, rx) = mpsc::channel();
    let h = std::thread::spawn(move || {
        f();
        let _ = tx.send(());
    });
    match rx.recv_timeout(Duration::from_secs(secs)) {
        Ok(()) => h.join().unwrap(),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            if let Err(e) = h.join() {
                std::panic::resume_unwind(e);
            }
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            panic!("the test did not finish within {} s: a deadlock or a lost wake-up?", secs)
        }
    }
}

pub fn sleep_ms(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// Wait (up to 5 s) until `cond()` holds.
pub fn eventually(what: &str, mut cond: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !cond() {
        assert!(t0.elapsed() < Duration::from_secs(5), "timed out waiting until {}", what);
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A critical section long enough for races to show: read, dawdle, write.
pub fn slow_increment(x: &mut u64) {
    let v = *x;
    for _ in 0..20 {
        std::hint::black_box(v);
        std::hint::spin_loop();
    }
    *x = v + 1;
}
