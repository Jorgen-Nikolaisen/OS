//! Tier 1: a ticket lock (OSTEP 28.11).
//!
//! A spinlock is not fair: when it is released, whoever happens to win the
//! race gets it, and an unlucky thread can wait forever. A ticket lock
//! serves threads in arrival order, like the numbers at a deli counter:
//!
//! * to acquire, take a ticket: `my = next.fetch_add(1)`, then wait until
//!   `serving == my`;
//! * to release, call the next number: `serving += 1`.
//!
//! The counters are `u32` and wrap around: use wrapping arithmetic.
//! `try_lock` must not take a ticket it cannot use right away (a ticket you
//! take must be served, or everyone behind you waits forever): take one
//! only if `next == serving`, with a single `compare_exchange` on `next`.
//!
//! Spin as in `spin.rs` (yield now and then), and use Acquire/Release.

#[allow(unused_imports)]
use crate::os;
use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
#[allow(unused_imports)]
use core::sync::atomic::{AtomicU32, Ordering};

pub struct TicketLock<T: ?Sized> {
    /// The next ticket to hand out.
    next: AtomicU32,
    /// The ticket being served (whose holder owns the lock).
    serving: AtomicU32,
    data: UnsafeCell<T>,
}

unsafe impl<T: ?Sized + Send> Send for TicketLock<T> {}
unsafe impl<T: ?Sized + Send> Sync for TicketLock<T> {}

impl<T> TicketLock<T> {
    pub const fn new(value: T) -> TicketLock<T> {
        TicketLock { next: AtomicU32::new(0), serving: AtomicU32::new(0), data: UnsafeCell::new(value) }
    }

    /// A lock whose counters start at `ticket` (to test wrap-around).
    #[doc(hidden)]
    pub const fn new_at(ticket: u32, value: T) -> TicketLock<T> {
        TicketLock { next: AtomicU32::new(ticket), serving: AtomicU32::new(ticket), data: UnsafeCell::new(value) }
    }

    pub fn into_inner(self) -> T {
        self.data.into_inner()
    }
}

impl<T: ?Sized> TicketLock<T> {
    pub fn lock(&self) -> TicketGuard<'_, T> {
        self.acquire();
        TicketGuard { lock: self }
    }

    pub fn try_lock(&self) -> Option<TicketGuard<'_, T>> {
        if self.try_acquire() {
            Some(TicketGuard { lock: self })
        } else {
            None
        }
    }

    /// Number of threads holding or waiting for the lock (for tests).
    pub fn queue_len(&self) -> u32 {
        self.next.load(Ordering::SeqCst).wrapping_sub(self.serving.load(Ordering::SeqCst))
    }

    fn acquire(&self) {
        // BEGIN SOLUTION
        let my = self.next.fetch_add(1, Ordering::Relaxed);
        let mut spins = 0u32;
        while self.serving.load(Ordering::Acquire) != my {
            spins += 1;
            if spins % 128 == 0 {
                os::yield_now();
            } else {
                core::hint::spin_loop();
            }
        }
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 1: TicketLock::acquire")
    }

    fn try_acquire(&self) -> bool {
        // BEGIN SOLUTION
        let s = self.serving.load(Ordering::Relaxed);
        self.next.compare_exchange(s, s.wrapping_add(1), Ordering::Acquire, Ordering::Relaxed).is_ok()
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 1: TicketLock::try_acquire")
    }

    fn release(&self) {
        // BEGIN SOLUTION
        // only the holder writes `serving`
        let s = self.serving.load(Ordering::Relaxed);
        self.serving.store(s.wrapping_add(1), Ordering::Release);
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 1: TicketLock::release")
    }
}

pub struct TicketGuard<'a, T: ?Sized> {
    lock: &'a TicketLock<T>,
}

impl<T: ?Sized> Deref for TicketGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.lock.data.get() }
    }
}

impl<T: ?Sized> DerefMut for TicketGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.lock.data.get() }
    }
}

impl<T: ?Sized> Drop for TicketGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.release();
    }
}
