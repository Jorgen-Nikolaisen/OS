//! Tier 3: a readers-writer lock (OSTEP 31.5).
//!
//! Any number of readers may hold the lock at the same time, or one writer
//! alone. OSTEP's simple version lets a steady stream of readers starve a
//! writer forever. Yours must **prefer writers**: once a writer is waiting,
//! new readers wait too, until the writer has had its turn.
//!
//! Keep the bookkeeping in a `Mutex<State>` and sleep on condition
//! variables (one for readers, one for writers works well). The data itself
//! lives outside the mutex, in an `UnsafeCell`, because readers use it in
//! parallel. The guards (given) call `read_unlock` / `write_unlock`.

use crate::{Condvar, Mutex};
use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};

#[derive(Default)]
struct State {
    /// Readers holding the lock.
    readers: usize,
    /// Is a writer holding the lock?
    writer: bool,
    /// Writers waiting for the lock.
    waiting_writers: usize,
}

pub struct RwLock<T: ?Sized> {
    state: Mutex<State>,
    readers_cv: Condvar,
    writers_cv: Condvar,
    data: UnsafeCell<T>,
}

unsafe impl<T: ?Sized + Send> Send for RwLock<T> {}
unsafe impl<T: ?Sized + Send + Sync> Sync for RwLock<T> {}

impl<T> RwLock<T> {
    pub const fn new(value: T) -> RwLock<T> {
        RwLock {
            state: Mutex::new(State { readers: 0, writer: false, waiting_writers: 0 }),
            readers_cv: Condvar::new(),
            writers_cv: Condvar::new(),
            data: UnsafeCell::new(value),
        }
    }

    pub fn into_inner(self) -> T {
        self.data.into_inner()
    }
}

impl<T: ?Sized> RwLock<T> {
    /// Shared access: waits while a writer holds or waits for the lock.
    pub fn read(&self) -> ReadGuard<'_, T> {
        // BEGIN SOLUTION
        let g = self.state.lock();
        let mut g = self.readers_cv.wait_while(g, |s| s.writer || s.waiting_writers > 0);
        g.readers += 1;
        ReadGuard { lock: self }
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 3: RwLock::read (return ReadGuard {{ lock: self }})")
    }

    /// Shared access if it can be had right now (it cannot while a writer
    /// holds or waits for the lock).
    pub fn try_read(&self) -> Option<ReadGuard<'_, T>> {
        // BEGIN SOLUTION
        let mut g = self.state.lock();
        if g.writer || g.waiting_writers > 0 {
            return None;
        }
        g.readers += 1;
        Some(ReadGuard { lock: self })
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 3: RwLock::try_read")
    }

    /// Exclusive access.
    pub fn write(&self) -> WriteGuard<'_, T> {
        // BEGIN SOLUTION
        let mut g = self.state.lock();
        g.waiting_writers += 1;
        let mut g = self.writers_cv.wait_while(g, |s| s.writer || s.readers > 0);
        g.waiting_writers -= 1;
        g.writer = true;
        WriteGuard { lock: self }
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 3: RwLock::write (return WriteGuard {{ lock: self }})")
    }

    /// Exclusive access if nobody holds the lock right now.
    pub fn try_write(&self) -> Option<WriteGuard<'_, T>> {
        // BEGIN SOLUTION
        let mut g = self.state.lock();
        if g.writer || g.readers > 0 {
            return None;
        }
        g.writer = true;
        Some(WriteGuard { lock: self })
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 3: RwLock::try_write")
    }

    fn read_unlock(&self) {
        // BEGIN SOLUTION
        let mut g = self.state.lock();
        g.readers -= 1;
        if g.readers == 0 && g.waiting_writers > 0 {
            self.writers_cv.notify_one();
        }
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 3: RwLock::read_unlock")
    }

    fn write_unlock(&self) {
        // BEGIN SOLUTION
        let mut g = self.state.lock();
        g.writer = false;
        if g.waiting_writers > 0 {
            self.writers_cv.notify_one();
        } else {
            self.readers_cv.notify_all();
        }
        // END SOLUTION
        // STUDENT: todo!("Lab 3 tier 3: RwLock::write_unlock")
    }
}

pub struct ReadGuard<'a, T: ?Sized> {
    lock: &'a RwLock<T>,
}

impl<T: ?Sized> Deref for ReadGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.lock.data.get() }
    }
}

impl<T: ?Sized> Drop for ReadGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.read_unlock();
    }
}

pub struct WriteGuard<'a, T: ?Sized> {
    lock: &'a RwLock<T>,
}

impl<T: ?Sized> Deref for WriteGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        unsafe { &*self.lock.data.get() }
    }
}

impl<T: ?Sized> DerefMut for WriteGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.lock.data.get() }
    }
}

impl<T: ?Sized> Drop for WriteGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.write_unlock();
    }
}
