//! Tier 2: condition variables (OSTEP chapter 30).
//!
//! `cv.wait(guard)` atomically releases the mutex and goes to sleep; when it
//! returns, the mutex is held again. `notify_one` wakes one waiter,
//! `notify_all` all of them. As always: **wait in a loop** that re-checks
//! the condition (`wait_while` does that for you), because wake-ups may be
//! spurious and another thread may get to the condition first.
//!
//! The hard part is atomicity: a notify that happens after the waiter
//! released the mutex but before it fell asleep must not be lost. One futex
//! word solves it - a sequence number that every notify increments:
//!
//! ```text
//!   wait:   s = seq; unlock; futex_wait(&seq, s); lock
//!   notify: seq += 1; futex_wake(&seq, 1 or all)
//! ```
//!
//! If a notify slips in before `futex_wait`, `seq != s` and futex_wait
//! returns immediately.
//!
//! Optional: count waiters, so that notify can skip the system call when
//! nobody waits. Careful - this is the "store buffering" pattern (waiter:
//! write `waiters`, read `seq`; notifier: write `seq`, read `waiters`).
//! With weaker orderings than `SeqCst` on all four accesses both sides can
//! see the old values, even on x86, and a wake-up is lost.

#[allow(unused_imports)]
use crate::os;
use crate::mutex::MutexGuard;
#[allow(unused_imports)]
use core::sync::atomic::{AtomicU32, Ordering};

pub struct Condvar {
    seq: AtomicU32,
    /// Number of threads in `wait` (for the optional optimisation).
    waiters: AtomicU32,
}

impl Condvar {
    pub const fn new() -> Condvar {
        Condvar { seq: AtomicU32::new(0), waiters: AtomicU32::new(0) }
    }

    /// Release the mutex, sleep until notified, re-acquire the mutex.
    pub fn wait<'a, T: ?Sized>(&self, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
        // BEGIN SOLUTION
        let mutex = guard.mutex;
        let s = self.seq.load(Ordering::SeqCst);
        self.waiters.fetch_add(1, Ordering::SeqCst);
        drop(guard);
        os::futex_wait(&self.seq, s);
        self.waiters.fetch_sub(1, Ordering::SeqCst);
        mutex.lock()
        // END SOLUTION
        // STUDENT: let _ = guard;
        // STUDENT: todo!("Lab 3 tier 2: Condvar::wait")
    }

    /// `wait` until `condition(&mut data)` is false.
    pub fn wait_while<'a, T: ?Sized>(
        &self,
        mut guard: MutexGuard<'a, T>,
        mut condition: impl FnMut(&mut T) -> bool,
    ) -> MutexGuard<'a, T> {
        while condition(&mut *guard) {
            guard = self.wait(guard);
        }
        guard
    }

    pub fn notify_one(&self) {
        // BEGIN SOLUTION
        self.seq.fetch_add(1, Ordering::SeqCst);
        if self.waiters.load(Ordering::SeqCst) > 0 {
            os::futex_wake(&self.seq, 1);
        }
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 2: Condvar::notify_one")
    }

    pub fn notify_all(&self) {
        // BEGIN SOLUTION
        self.seq.fetch_add(1, Ordering::SeqCst);
        if self.waiters.load(Ordering::SeqCst) > 0 {
            os::futex_wake(&self.seq, u32::MAX);
        }
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 2: Condvar::notify_all")
    }
}

impl Default for Condvar {
    fn default() -> Condvar {
        Condvar::new()
    }
}
