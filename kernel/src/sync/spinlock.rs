//! Spinlocks.
//!
//! A spinlock busy-waits until the lock is free. While a hart holds one,
//! interrupts are disabled on that hart: otherwise an interrupt handler that
//! wants the same lock would spin forever on a lock its own hart holds.
//!
//! Rules of thumb:
//! * hold spinlocks briefly, never across anything that can sleep;
//! * acquire nested locks in a consistent global order (see ARCHITECTURE.md).
#![allow(dead_code)] // a toolbox: not every helper is used (yet)

use crate::cpu::{cpuid, pop_off, push_off};
use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// The bare lock, without data. Used directly where a lock must be released
/// by different code than the code that acquired it (the scheduler lock is
/// handed across a context switch).
pub struct RawSpinLock {
    locked: AtomicBool,
    /// hartid + 1 of the holder, 0 when free (for diagnostics).
    holder: AtomicUsize,
    name: &'static str,
}

impl RawSpinLock {
    pub const fn new(name: &'static str) -> Self {
        RawSpinLock { locked: AtomicBool::new(false), holder: AtomicUsize::new(0), name }
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Acquire the lock, disabling interrupts on this hart.
    pub fn acquire(&self) {
        push_off();
        if self.holding() {
            panic!("spinlock '{}': acquired twice by cpu {} (deadlock)", self.name, cpuid());
        }
        let mut spins: u64 = 0;
        let mut started = 0u64;
        while self
            .locked
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
            spins += 1;
            // Deadlock detector: complain if we spin for more than 10 s.
            if spins % (1 << 20) == 0 {
                let now = crate::timer::now_us();
                if started == 0 {
                    started = now;
                } else if now - started > 10_000_000 {
                    let h = self.holder.load(Ordering::Relaxed);
                    panic!(
                        "spinlock '{}': cpu {} spun for 10 s, held by cpu {} (deadlock?)",
                        self.name,
                        cpuid(),
                        h as isize - 1
                    );
                }
            }
        }
        self.holder.store(cpuid() + 1, Ordering::Relaxed);
    }

    /// Try to acquire without spinning.
    pub fn try_acquire(&self) -> bool {
        push_off();
        if self
            .locked
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            self.holder.store(cpuid() + 1, Ordering::Relaxed);
            true
        } else {
            pop_off();
            false
        }
    }

    /// Release the lock and restore this hart's interrupt state.
    pub fn release(&self) {
        if !self.holding() {
            panic!("spinlock '{}': released by cpu {} which does not hold it", self.name, cpuid());
        }
        self.holder.store(0, Ordering::Relaxed);
        self.locked.store(false, Ordering::Release);
        pop_off();
    }

    /// Does *this hart* hold the lock? (Call with interrupts off.)
    pub fn holding(&self) -> bool {
        self.locked.load(Ordering::Relaxed) && self.holder.load(Ordering::Relaxed) == cpuid() + 1
    }

    /// Is the lock held by anyone? (Racy; for diagnostics.)
    pub fn is_locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed)
    }
}

/// A spinlock protecting a value of type `T`.
pub struct SpinLock<T: ?Sized> {
    raw: RawSpinLock,
    data: UnsafeCell<T>,
}

unsafe impl<T: ?Sized + Send> Sync for SpinLock<T> {}
unsafe impl<T: ?Sized + Send> Send for SpinLock<T> {}

impl<T> SpinLock<T> {
    pub const fn new(name: &'static str, value: T) -> Self {
        SpinLock { raw: RawSpinLock::new(name), data: UnsafeCell::new(value) }
    }
}

impl<T: ?Sized> SpinLock<T> {
    pub fn lock(&self) -> SpinLockGuard<'_, T> {
        self.raw.acquire();
        SpinLockGuard { lock: self }
    }

    pub fn try_lock(&self) -> Option<SpinLockGuard<'_, T>> {
        if self.raw.try_acquire() {
            Some(SpinLockGuard { lock: self })
        } else {
            None
        }
    }

    pub fn holding(&self) -> bool {
        self.raw.holding()
    }

    pub fn raw(&self) -> &RawSpinLock {
        &self.raw
    }

    /// Access the data without locking.
    ///
    /// # Safety
    /// The caller must guarantee no one else accesses it concurrently
    /// (e.g. during single-threaded boot, or in a panic handler).
    pub unsafe fn get_unchecked(&self) -> &mut T {
        &mut *self.data.get()
    }
}

pub struct SpinLockGuard<'a, T: ?Sized> {
    lock: &'a SpinLock<T>,
}

impl<'a, T: ?Sized> SpinLockGuard<'a, T> {
    /// The lock this guard belongs to (used by `sleep` to re-acquire it).
    pub fn spinlock(&self) -> &'a SpinLock<T> {
        self.lock
    }
}

impl<T: ?Sized> Deref for SpinLockGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.lock.data.get() }
    }
}

impl<T: ?Sized> DerefMut for SpinLockGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.lock.data.get() }
    }
}

impl<T: ?Sized> Drop for SpinLockGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.raw.release();
    }
}
