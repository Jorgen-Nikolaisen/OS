//! Sleep locks: locks that put the waiting thread to sleep instead of
//! spinning. Use them for long critical sections that may themselves sleep
//! (disk I/O, page-ins); never use them in interrupt handlers.
#![allow(dead_code)] // a toolbox: not every helper is used (yet)

use super::spinlock::SpinLock;
use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};

struct State {
    locked: bool,
    /// tid of the holder (for debugging), 0 if free
    holder: usize,
}

pub struct SleepLock<T: ?Sized> {
    state: SpinLock<State>,
    data: UnsafeCell<T>,
}

unsafe impl<T: ?Sized + Send> Sync for SleepLock<T> {}
unsafe impl<T: ?Sized + Send> Send for SleepLock<T> {}

impl<T> SleepLock<T> {
    pub const fn new(name: &'static str, value: T) -> Self {
        SleepLock {
            state: SpinLock::new(name, State { locked: false, holder: 0 }),
            data: UnsafeCell::new(value),
        }
    }

    pub fn into_inner(self) -> T {
        self.data.into_inner()
    }
}

impl<T: ?Sized> SleepLock<T> {
    fn chan(&self) -> usize {
        self as *const Self as *const () as usize
    }

    pub fn lock(&self) -> SleepLockGuard<'_, T> {
        let mut st = self.state.lock();
        while st.locked {
            st = crate::task::sleep(self.chan(), st);
        }
        st.locked = true;
        st.holder = crate::task::current_tid();
        drop(st);
        SleepLockGuard { lock: self }
    }

    pub fn try_lock(&self) -> Option<SleepLockGuard<'_, T>> {
        let mut st = self.state.lock();
        if st.locked {
            return None;
        }
        st.locked = true;
        st.holder = crate::task::current_tid();
        Some(SleepLockGuard { lock: self })
    }

    /// Does the calling thread hold this lock?
    pub fn holding(&self) -> bool {
        let st = self.state.lock();
        st.locked && st.holder == crate::task::current_tid()
    }

    /// # Safety
    /// No other access may happen concurrently.
    pub unsafe fn get_unchecked(&self) -> &mut T {
        &mut *self.data.get()
    }
}

pub struct SleepLockGuard<'a, T: ?Sized> {
    lock: &'a SleepLock<T>,
}

impl<T: ?Sized> Deref for SleepLockGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.lock.data.get() }
    }
}

impl<T: ?Sized> DerefMut for SleepLockGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.lock.data.get() }
    }
}

impl<T: ?Sized> Drop for SleepLockGuard<'_, T> {
    fn drop(&mut self) {
        let mut st = self.lock.state.lock();
        st.locked = false;
        st.holder = 0;
        crate::task::wakeup(self.lock.chan());
        drop(st);
    }
}
