//! The user-space global allocator.
//!
//! Memory comes from the kernel via `sbrk`. Which algorithm manages it is
//! chosen at program start from the boot option `malloc=`:
//!
//! * `bump` (default) - `vm::malloc::bump::Bump`, never reuses memory;
//! * `freelist` - `vm::malloc::freelist::FreeList`, your Lab 2 allocator.

use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use vm::malloc::{bump::Bump, freelist::FreeList, AllocStats, Allocator, Heap};

/// Grow the heap with sbrk.
pub struct SbrkHeap;

impl Heap for SbrkHeap {
    fn grow(&mut self, bytes: usize) -> Option<(usize, usize)> {
        let bytes = (bytes + 4095) & !4095;
        let old = crate::syscall::sbrk(bytes as isize).ok()?;
        Some((old, bytes))
    }
}

const MODE_BUMP: u8 = 0;
const MODE_FREELIST: u8 = 1;

struct UserHeap {
    lock: AtomicBool,
    mode: AtomicU8,
    bump: UnsafeCell<Bump<SbrkHeap>>,
    freelist: UnsafeCell<FreeList<SbrkHeap>>,
}

unsafe impl Sync for UserHeap {}

impl UserHeap {
    fn lock(&self) {
        while self.lock.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            crate::syscall::yield_now();
        }
    }
    fn unlock(&self) {
        self.lock.store(false, Ordering::Release);
    }
    fn backend(&self) -> &mut dyn Allocator {
        unsafe {
            if self.mode.load(Ordering::Relaxed) == MODE_FREELIST {
                &mut *self.freelist.get()
            } else {
                &mut *self.bump.get()
            }
        }
    }
}

unsafe impl GlobalAlloc for UserHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.lock();
        let p = self.backend().alloc(layout);
        self.unlock();
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.lock();
        self.backend().dealloc(ptr, layout);
        self.unlock();
    }
}

#[global_allocator]
static HEAP: UserHeap = UserHeap {
    lock: AtomicBool::new(false),
    mode: AtomicU8::new(MODE_BUMP),
    bump: UnsafeCell::new(Bump::new(SbrkHeap)),
    freelist: UnsafeCell::new(FreeList::new(SbrkHeap)),
};

/// Pick the allocator (called once from `_start`, before any allocation).
pub fn init() {
    let mut buf = [0u8; 16];
    if let Ok(n) = crate::syscall::kconfig("malloc", &mut buf) {
        if &buf[..n] == b"freelist" {
            HEAP.mode.store(MODE_FREELIST, Ordering::Relaxed);
        }
    }
}

/// Name of the allocator in use.
pub fn allocator_name() -> &'static str {
    if HEAP.mode.load(Ordering::Relaxed) == MODE_FREELIST {
        "freelist"
    } else {
        "bump"
    }
}

pub fn stats() -> AllocStats {
    HEAP.lock();
    let s = HEAP.backend().stats();
    HEAP.unlock();
    s
}
