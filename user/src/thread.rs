//! Threads: `thread::spawn(|| ...)` and `join`, like `std::thread`.
//!
//! Each thread gets a 64 KiB stack allocated from the heap and runs on
//! whatever CPU the kernel's scheduler picks - threads of one process really
//! do run in parallel on a multi-core machine.

use crate::syscall::{ret, syscall1, syscall3};
use abi::{nr, Errno};
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::UnsafeCell;

pub const STACK_SIZE: usize = 64 * 1024;

struct Slot<T>(UnsafeCell<Option<T>>);
unsafe impl<T: Send> Sync for Slot<T> {}
unsafe impl<T: Send> Send for Slot<T> {}

struct Start<F, T> {
    f: F,
    slot: Arc<Slot<T>>,
}

pub struct JoinHandle<T> {
    tid: usize,
    slot: Arc<Slot<T>>,
    stack: Option<Vec<u8>>,
}

extern "C" fn trampoline<F: FnOnce() -> T, T>(arg: usize) -> ! {
    let start = unsafe { Box::from_raw(arg as *mut Start<F, T>) };
    let Start { f, slot } = *start;
    let v = f();
    unsafe { *slot.0.get() = Some(v) };
    drop(slot);
    exit(0)
}

/// Start a new thread running `f`.
pub fn spawn<F, T>(f: F) -> Result<JoinHandle<T>, Errno>
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    let stack: Vec<u8> = alloc::vec![0u8; STACK_SIZE];
    let top = (stack.as_ptr() as usize + STACK_SIZE) & !0xf;
    let slot = Arc::new(Slot(UnsafeCell::new(None)));
    let start = Box::into_raw(Box::new(Start { f, slot: slot.clone() }));
    match ret(syscall3(nr::THREAD_CREATE, trampoline::<F, T> as *const () as usize, start as usize, top)) {
        Ok(tid) => Ok(JoinHandle { tid, slot, stack: Some(stack) }),
        Err(e) => {
            drop(unsafe { Box::from_raw(start) });
            Err(e)
        }
    }
}

impl<T> JoinHandle<T> {
    pub fn tid(&self) -> usize {
        self.tid
    }

    /// Wait for the thread to finish and return what its closure returned.
    pub fn join(mut self) -> Result<T, Errno> {
        ret(syscall1(nr::THREAD_JOIN, self.tid))?;
        // The thread is gone: its stack can be freed now.
        drop(self.stack.take());
        let v = unsafe { (*self.slot.0.get()).take() };
        v.ok_or(Errno::ESRCH)
    }
}

impl<T> Drop for JoinHandle<T> {
    fn drop(&mut self) {
        // Not joined: the thread may still be running on this stack, so we
        // must never free it.
        if let Some(s) = self.stack.take() {
            core::mem::forget(s);
        }
    }
}

/// End the calling thread (the process lives on while other threads exist).
pub fn exit(code: i32) -> ! {
    syscall1(nr::THREAD_EXIT, code as usize);
    unreachable!()
}

pub fn current_tid() -> usize {
    crate::process::gettid()
}
