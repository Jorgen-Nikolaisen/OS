//! The bump allocator (given): hand out memory by advancing a pointer;
//! `free` does nothing. Fast and simple, but memory is never reused.

use super::{AllocStats, Allocator, Heap};
use core::alloc::Layout;

/// Ask the heap for at least this much at a time.
const CHUNK: usize = 64 * 1024;

pub struct Bump<H: Heap> {
    heap: H,
    next: usize,
    end: usize,
    stats: AllocStats,
}

impl<H: Heap> Bump<H> {
    pub const fn new(heap: H) -> Self {
        Bump { heap, next: 0, end: 0, stats: AllocStats { bytes_in_use: 0, bytes_from_heap: 0, allocs: 0, frees: 0 } }
    }
}

const fn align_up(x: usize, a: usize) -> usize {
    (x + a - 1) & !(a - 1)
}

impl<H: Heap> Allocator for Bump<H> {
    unsafe fn alloc(&mut self, layout: Layout) -> *mut u8 {
        let mut start = align_up(self.next, layout.align());
        if self.next == 0 || start + layout.size() > self.end {
            let want = (layout.size() + layout.align()).max(CHUNK);
            let (base, len) = match self.heap.grow(want) {
                Some(r) => r,
                None => return core::ptr::null_mut(),
            };
            self.stats.bytes_from_heap += len;
            if base != self.end {
                // not contiguous with what we had: start over in the new chunk
                self.next = base;
            }
            self.end = base + len;
            start = align_up(self.next, layout.align());
            if start + layout.size() > self.end {
                return core::ptr::null_mut();
            }
        }
        self.next = start + layout.size();
        self.stats.allocs += 1;
        self.stats.bytes_in_use += layout.size();
        start as *mut u8
    }

    unsafe fn dealloc(&mut self, _ptr: *mut u8, layout: Layout) {
        // memory is never reused
        self.stats.frees += 1;
        self.stats.bytes_in_use -= layout.size();
    }

    fn stats(&self) -> AllocStats {
        self.stats
    }
}
