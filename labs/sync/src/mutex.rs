//! Tier 2: a mutex that sleeps instead of spinning (OSTEP 28.14-28.15).
//!
//! A thread that waits for a spinlock burns CPU time. This mutex puts it to
//! sleep with the futex. The classic design (Ulrich Drepper, "Futexes Are
//! Tricky") keeps one 32-bit word with three states:
//!
//! ```text
//!   0  unlocked
//!   1  locked, nobody waiting
//!   2  locked, and maybe someone is waiting (sleeping in futex_wait)
//! ```
//!
//! * lock, fast path: `compare_exchange(0, 1)`. Uncontended locking must
//!   make **no system call**.
//! * lock, slow path: set the state to 2 (`swap(2)`); if the old value was
//!   0, the lock is yours (state 2 is merely pessimistic). Otherwise sleep
//!   with `futex_wait(&state, 2)` and try again.
//! * unlock: `swap(0)`; only if the old value was 2 might someone be
//!   sleeping: then `futex_wake(&state, 1)`. Unlocking a lock nobody waits
//!   for must make **no system call**.
//!
//! (You may spin for a little while before going to sleep; that often pays
//! off when critical sections are short.)

use crate::os;
use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
#[allow(unused_imports)]
use core::sync::atomic::{AtomicU32, Ordering};

pub struct Mutex<T: ?Sized> {
    state: AtomicU32,
    data: UnsafeCell<T>,
}

unsafe impl<T: ?Sized + Send> Send for Mutex<T> {}
unsafe impl<T: ?Sized + Send> Sync for Mutex<T> {}

impl<T> Mutex<T> {
    pub const fn new(value: T) -> Mutex<T> {
        Mutex { state: AtomicU32::new(0), data: UnsafeCell::new(value) }
    }

    pub fn into_inner(self) -> T {
        self.data.into_inner()
    }
}

impl<T: ?Sized> Mutex<T> {
    pub fn lock(&self) -> MutexGuard<'_, T> {
        self.acquire();
        MutexGuard { mutex: self }
    }

    pub fn try_lock(&self) -> Option<MutexGuard<'_, T>> {
        if self.try_acquire() {
            Some(MutexGuard { mutex: self })
        } else {
            None
        }
    }

    pub fn get_mut(&mut self) -> &mut T {
        self.data.get_mut()
    }

    fn acquire(&self) {
        // BEGIN SOLUTION
        if self.state.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok() {
            return;
        }
        // Spin a little: the holder may be about to release it.
        for _ in 0..64 {
            core::hint::spin_loop();
            if self.state.load(Ordering::Relaxed) == 0
                && self.state.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok()
            {
                return;
            }
        }
        while self.state.swap(2, Ordering::Acquire) != 0 {
            os::futex_wait(&self.state, 2);
        }
        // END SOLUTION
        // STUDENT: let _ = os::futex_wait as fn(&AtomicU32, u32);
        // STUDENT: todo!("Lab 3 tier 2: Mutex::acquire")
    }

    fn try_acquire(&self) -> bool {
        // BEGIN SOLUTION
        self.state.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok()
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 2: Mutex::try_acquire")
    }

    /// # Safety
    /// The caller must hold the lock (used by `Condvar`).
    pub(crate) unsafe fn release(&self) {
        // BEGIN SOLUTION
        if self.state.swap(0, Ordering::Release) == 2 {
            os::futex_wake(&self.state, 1);
        }
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 2: Mutex::release")
    }
}

/// Holding one means holding the lock; dropping it unlocks.
pub struct MutexGuard<'a, T: ?Sized> {
    pub(crate) mutex: &'a Mutex<T>,
}

impl<T: ?Sized> Deref for MutexGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.mutex.data.get() }
    }
}

impl<T: ?Sized> DerefMut for MutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.mutex.data.get() }
    }
}

impl<T: ?Sized> Drop for MutexGuard<'_, T> {
    fn drop(&mut self) {
        unsafe { self.mutex.release() }
    }
}
