//! Tier 3: counting semaphores (OSTEP chapter 31).
//!
//! A semaphore holds a count of available "permits". `acquire` (Dijkstra's
//! P, "wait") takes one, sleeping while there are none; `release` (V,
//! "post") gives one back and wakes a waiter. A semaphore with one permit
//! is a lock; with N permits it limits how many threads do something at
//! once; with 0 it lets one thread wait for another's signal.
//!
//! Build it from your `Mutex` and `Condvar` (OSTEP 31.7, "Zemaphores").

use crate::{Condvar, Mutex};

pub struct Semaphore {
    permits: Mutex<usize>,
    cv: Condvar,
}

impl Semaphore {
    pub const fn new(permits: usize) -> Semaphore {
        Semaphore { permits: Mutex::new(permits), cv: Condvar::new() }
    }

    /// Take a permit, waiting until one is available.
    pub fn acquire(&self) {
        // BEGIN SOLUTION
        let g = self.permits.lock();
        let mut g = self.cv.wait_while(g, |n| *n == 0);
        *g -= 1;
        // END SOLUTION
        // STUDENT: let _ = (&self.permits, &self.cv);
        // STUDENT: todo!("Lab 3 tier 3: Semaphore::acquire")
    }

    /// Take a permit if one is available right now.
    pub fn try_acquire(&self) -> bool {
        // BEGIN SOLUTION
        let mut g = self.permits.lock();
        if *g > 0 {
            *g -= 1;
            true
        } else {
            false
        }
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 3: Semaphore::try_acquire")
    }

    /// Give a permit back (or add a new one).
    pub fn release(&self) {
        // BEGIN SOLUTION
        *self.permits.lock() += 1;
        self.cv.notify_one();
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 3: Semaphore::release")
    }

    /// Permits available right now (only a hint).
    pub fn available(&self) -> usize {
        *self.permits.lock()
    }
}
