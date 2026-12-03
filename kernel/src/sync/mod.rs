//! Kernel synchronization primitives.
//!
//! * [`SpinLock`] - busy-waiting lock, disables interrupts while held.
//! * [`SleepLock`] - blocking lock for long critical sections.
//! * [`Once`] - a value initialised exactly once (during boot).
//! * sleep/wakeup (condition-variable style waiting) lives in `task`.
#![allow(dead_code)] // a toolbox: not every helper is used (yet)

pub mod sleeplock;
pub mod spinlock;

#[allow(unused_imports)]
pub use sleeplock::{SleepLock, SleepLockGuard};
pub use spinlock::{RawSpinLock, SpinLock, SpinLockGuard};

use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicU8, Ordering};

/// A cell that is written once (typically during boot) and read many times.
pub struct Once<T> {
    state: AtomicU8, // 0 = empty, 1 = initialising, 2 = ready
    value: UnsafeCell<MaybeUninit<T>>,
}

unsafe impl<T: Send + Sync> Sync for Once<T> {}
unsafe impl<T: Send> Send for Once<T> {}

impl<T> Once<T> {
    pub const fn new() -> Self {
        Once { state: AtomicU8::new(0), value: UnsafeCell::new(MaybeUninit::uninit()) }
    }

    /// Store the value. Panics if called twice.
    pub fn set(&self, v: T) {
        if self.state.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).is_err() {
            panic!("Once::set called twice");
        }
        unsafe { (*self.value.get()).write(v) };
        self.state.store(2, Ordering::Release);
    }

    pub fn get(&self) -> Option<&T> {
        if self.state.load(Ordering::Acquire) == 2 {
            Some(unsafe { (*self.value.get()).assume_init_ref() })
        } else {
            None
        }
    }

    pub fn is_set(&self) -> bool {
        self.state.load(Ordering::Acquire) == 2
    }
}

impl<T> core::ops::Deref for Once<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.get().expect("Once used before initialisation")
    }
}
