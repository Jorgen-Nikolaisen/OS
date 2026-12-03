//! Synchronization for user programs: the Lab 3 primitives (labs/sync),
//! running on Niko OS futexes.
//!
//! ```ignore
//! use user_lib::sync::{Mutex, Condvar};
//! static COUNTER: Mutex<u64> = Mutex::new(0);
//! *COUNTER.lock() += 1;
//! ```

use core::sync::atomic::AtomicU32;

pub use sync::lockdep::{CheckedMutex, LockDep, Report};
pub use sync::{
    channel, Barrier, Condvar, Mutex, MutexGuard, ReadGuard, Receiver, RwLock, Semaphore, Sender, SpinGuard, SpinLock,
    TicketGuard, TicketLock, WriteGuard,
};

// The operating-system hooks the sync crate calls (see labs/sync/src/os.rs).

#[no_mangle]
fn __niko_futex_wait(word: &AtomicU32, expected: u32) {
    let _ = crate::syscall::futex_wait(word, expected);
}

#[no_mangle]
fn __niko_futex_wake(word: &AtomicU32, n: u32) {
    let _ = crate::syscall::futex_wake(word, n);
}

#[no_mangle]
fn __niko_yield() {
    crate::syscall::yield_now();
}

#[no_mangle]
fn __niko_thread_id() -> u64 {
    crate::process::gettid() as u64
}
