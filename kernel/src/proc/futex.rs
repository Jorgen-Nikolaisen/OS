//! Futexes ("fast user-space mutexes"): the kernel half of user-space locks.
//!
//! A user-space lock is just a 32-bit word in memory. While it is
//! uncontended, user code takes and releases it with atomic instructions and
//! never enters the kernel. Only when a thread must *wait* does it call
//! `futex(addr, WAIT, val)`: "put me to sleep, but only if `*addr` still
//! equals `val`". The check and going to sleep are atomic with respect to
//! `futex(addr, WAKE, n)`, which closes the lost-wakeup race.
//!
//! Waiters are kept in one FIFO list keyed by (address space, address); each
//! waiter sleeps on its own channel so `WAKE n` wakes exactly n of them.

use crate::mm::addr::PAGE_SIZE;
use crate::sync::SpinLock;
use crate::task::{self, current_killed};
use abi::Errno;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};

struct Waiter {
    /// Identifies the address space (pointer to the process).
    space: usize,
    va: usize,
    slot: usize,
}

static WAITERS: SpinLock<Vec<Waiter>> = SpinLock::new("futex", Vec::new());

/// A unique sleep channel per task slot.
static CHANNELS: [u8; crate::task::NTASK] = [0; crate::task::NTASK];

fn chan(slot: usize) -> usize {
    &CHANNELS[slot] as *const u8 as usize
}

/// futex(va, WAIT, expected)
pub fn wait(va: usize, expected: u32) -> Result<usize, Errno> {
    if va % 4 != 0 {
        return Err(Errno::EINVAL);
    }
    let p = task::current_process();
    let space = Arc::as_ptr(&p) as usize;
    let me = task::current().slot();
    // Find the word (faulting it in if needed) before taking the spinlock.
    // Keep the address space locked until we are queued, so that the page
    // cannot be swapped out or unmapped while we look at its frame.
    let mut mm = p.mm.lock();
    let pa = mm.page_for_read(va)? + va % PAGE_SIZE;

    let mut q = WAITERS.lock();
    let word = unsafe { &*(pa as *const AtomicU32) };
    if word.load(Ordering::SeqCst) != expected {
        return Err(Errno::EAGAIN);
    }
    q.push(Waiter { space, va, slot: me });
    drop(mm);
    loop {
        q = task::sleep(chan(me), q);
        if !q.iter().any(|w| w.slot == me) {
            return Ok(0); // a WAKE removed us
        }
        if current_killed() {
            q.retain(|w| w.slot != me);
            return Err(Errno::EINTR);
        }
        // spurious wakeup: keep waiting
    }
}

/// futex(va, WAKE, n): wake up to `n` waiters, oldest first.
pub fn wake(va: usize, n: usize) -> Result<usize, Errno> {
    if va % 4 != 0 {
        return Err(Errno::EINVAL);
    }
    let p = task::current_process();
    let space = Arc::as_ptr(&p) as usize;
    let mut q = WAITERS.lock();
    let mut woken = 0;
    let mut i = 0;
    while i < q.len() && woken < n {
        if q[i].space == space && q[i].va == va {
            let w = q.remove(i);
            task::wakeup(chan(w.slot));
            woken += 1;
        } else {
            i += 1;
        }
    }
    Ok(woken)
}
