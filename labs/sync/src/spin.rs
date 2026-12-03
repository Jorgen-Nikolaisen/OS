//! Tier 1: a spinlock (OSTEP 28.7-28.9).
//!
//! One atomic flag: `false` = free, `true` = held. To acquire, atomically
//! change it from `false` to `true` (`compare_exchange`, or `swap` =
//! test-and-set); if that fails, someone else holds the lock: try again.
//!
//! Do better than the simplest loop:
//!
//! * **test-and-test-and-set**: while the lock is held, spin on a plain
//!   `load` and only retry the atomic exchange when it looks free (an
//!   exchange makes the cache line bounce between CPUs; a load does not);
//! * after spinning a while, **yield** the CPU (`os::yield_now`, OSTEP
//!   28.13): the holder may be waiting for the very CPU we are wasting.
//!
//! Memory ordering: acquiring needs `Ordering::Acquire` and releasing
//! `Ordering::Release`, so that what one critical section wrote is visible
//! to the next one. (The tests cannot catch a wrong ordering on x86 or in
//! QEMU; your grader may read your code.)
//!
//! The guard (`SpinGuard`) is given: `lock()` returns it, and dropping it
//! releases the lock.

#[allow(unused_imports)]
use crate::os;
use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
#[allow(unused_imports)]
use core::sync::atomic::{AtomicBool, Ordering};

pub struct SpinLock<T: ?Sized> {
    locked: AtomicBool,
    data: UnsafeCell<T>,
}

unsafe impl<T: ?Sized + Send> Send for SpinLock<T> {}
unsafe impl<T: ?Sized + Send> Sync for SpinLock<T> {}

impl<T> SpinLock<T> {
    pub const fn new(value: T) -> SpinLock<T> {
        SpinLock { locked: AtomicBool::new(false), data: UnsafeCell::new(value) }
    }

    pub fn into_inner(self) -> T {
        self.data.into_inner()
    }
}

impl<T: ?Sized> SpinLock<T> {
    /// Spin until the lock is ours.
    pub fn lock(&self) -> SpinGuard<'_, T> {
        self.acquire();
        SpinGuard { lock: self }
    }

    /// Take the lock if it is free right now.
    pub fn try_lock(&self) -> Option<SpinGuard<'_, T>> {
        if self.try_acquire() {
            Some(SpinGuard { lock: self })
        } else {
            None
        }
    }

    /// Is it held (by anyone)? Only a hint: it may change right away.
    pub fn is_locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed)
    }

    fn acquire(&self) {
        // BEGIN SOLUTION
        loop {
            if self.locked.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok() {
                return;
            }
            let mut spins = 0u32;
            while self.locked.load(Ordering::Relaxed) {
                spins += 1;
                if spins % 128 == 0 {
                    os::yield_now();
                } else {
                    core::hint::spin_loop();
                }
            }
        }
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 1: SpinLock::acquire")
    }

    fn try_acquire(&self) -> bool {
        // BEGIN SOLUTION
        self.locked.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok()
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 1: SpinLock::try_acquire")
    }

    fn release(&self) {
        // BEGIN SOLUTION
        self.locked.store(false, Ordering::Release);
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 1: SpinLock::release")
    }
}

pub struct SpinGuard<'a, T: ?Sized> {
    lock: &'a SpinLock<T>,
}

impl<T: ?Sized> Deref for SpinGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.lock.data.get() }
    }
}

impl<T: ?Sized> DerefMut for SpinGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.lock.data.get() }
    }
}

impl<T: ?Sized> Drop for SpinGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.release();
    }
}
