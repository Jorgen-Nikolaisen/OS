//! What the primitives need from the operating system (given).
//!
//! * [`futex_wait`]`(word, expected)`: if `*word == expected`, sleep until
//!   someone calls `futex_wake` on `word`. The check and going to sleep are
//!   one atomic step with respect to `futex_wake`, so a wake-up between
//!   your last look at the word and the call cannot be lost. It may also
//!   return for no reason ("spurious wake-up"): always re-check your
//!   condition in a loop.
//! * [`futex_wake`]`(word, n)`: wake up to `n` threads sleeping on `word`.
//! * [`yield_now`]: let another thread run.
//! * [`thread_id`]: a number identifying the calling thread.
//!
//! In Niko OS these are system calls (`user_lib` provides them). On the
//! host they are emulated with std, and [`futex_calls`] counts how often the
//! calling thread used them, so tests can check that an uncontended lock
//! never enters the kernel.

#[cfg(not(feature = "std"))]
use core::sync::atomic::AtomicU32;

#[cfg(not(feature = "std"))]
extern "Rust" {
    // Defined by user_lib (user/src/sync.rs).
    fn __niko_futex_wait(word: &AtomicU32, expected: u32);
    fn __niko_futex_wake(word: &AtomicU32, n: u32);
    fn __niko_yield();
    fn __niko_thread_id() -> u64;
}

#[cfg(not(feature = "std"))]
pub fn futex_wait(word: &AtomicU32, expected: u32) {
    unsafe { __niko_futex_wait(word, expected) }
}

#[cfg(not(feature = "std"))]
pub fn futex_wake(word: &AtomicU32, n: u32) {
    unsafe { __niko_futex_wake(word, n) }
}

#[cfg(not(feature = "std"))]
pub fn yield_now() {
    unsafe { __niko_yield() }
}

#[cfg(not(feature = "std"))]
pub fn thread_id() -> u64 {
    unsafe { __niko_thread_id() }
}

#[cfg(feature = "std")]
pub use host::*;

#[cfg(feature = "std")]
mod host {
    //! A faithful futex emulation: waiters queue up per address (FIFO), and
    //! `futex_wake(word, n)` wakes exactly the first `n` of them - like the
    //! Niko OS kernel. No spurious wake-ups, no timeouts.
    use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
    use std::cell::Cell;
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Arc, Condvar, LazyLock, Mutex};

    struct Waiter {
        woken: Mutex<bool>,
        cv: Condvar,
    }

    static QUEUES: LazyLock<Mutex<HashMap<usize, VecDeque<Arc<Waiter>>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

    thread_local! {
        static WAITS: Cell<u64> = const { Cell::new(0) };
        static WAKES: Cell<u64> = const { Cell::new(0) };
        static TID: Cell<u64> = const { Cell::new(0) };
    }
    static NEXT_TID: AtomicU64 = AtomicU64::new(1);

    pub fn futex_wait(word: &AtomicU32, expected: u32) {
        WAITS.with(|c| c.set(c.get() + 1));
        let me = Arc::new(Waiter { woken: Mutex::new(false), cv: Condvar::new() });
        {
            let mut q = QUEUES.lock().unwrap();
            // checking and queueing under the same lock as futex_wake makes
            // "check, then sleep" atomic
            if word.load(Ordering::SeqCst) != expected {
                return;
            }
            q.entry(word as *const AtomicU32 as usize).or_default().push_back(me.clone());
        }
        let mut woken = me.woken.lock().unwrap();
        while !*woken {
            woken = me.cv.wait(woken).unwrap();
        }
    }

    pub fn futex_wake(word: &AtomicU32, n: u32) {
        WAKES.with(|c| c.set(c.get() + 1));
        let mut q = QUEUES.lock().unwrap();
        let addr = word as *const AtomicU32 as usize;
        if let Some(waiters) = q.get_mut(&addr) {
            for _ in 0..n {
                let Some(w) = waiters.pop_front() else { break };
                *w.woken.lock().unwrap() = true;
                w.cv.notify_one();
            }
            if waiters.is_empty() {
                q.remove(&addr);
            }
        }
    }

    pub fn yield_now() {
        std::thread::yield_now();
    }

    pub fn thread_id() -> u64 {
        TID.with(|t| {
            if t.get() == 0 {
                t.set(NEXT_TID.fetch_add(1, Ordering::Relaxed));
            }
            t.get()
        })
    }

    /// (futex_wait calls, futex_wake calls) made by the calling thread so far.
    pub fn futex_calls() -> (u64, u64) {
        (WAITS.with(|c| c.get()), WAKES.with(|c| c.get()))
    }
}
