//! The kernel heap: a binary buddy allocator behind Rust's `GlobalAlloc`,
//! so kernel code can use `Box`, `Vec`, `Arc`, `BTreeMap`, ...
//!
//! The heap is one power-of-two sized region. A request is rounded up to a
//! power of two ("order"); a free block of that order is taken from the free
//! list, splitting a larger block in halves ("buddies") if necessary. On free,
//! a block is merged with its buddy whenever the buddy is free as well.
//!
//! Each order has a doubly-linked free list threaded through the free blocks
//! and a bitmap saying which blocks of that order are free, so allocation,
//! freeing and merging are all O(log heap size).

use crate::sync::SpinLock;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr::null_mut;

const MIN_ORDER: usize = 4; // 16-byte blocks (two pointers)
pub const MAX_ORDER: usize = 24; // 16 MiB heap
pub const HEAP_SIZE: usize = 1 << MAX_ORDER;
const NORDERS: usize = MAX_ORDER + 1;

/// Total bits needed for all bitmaps: sum over orders of (HEAP_SIZE >> order).
const BITMAP_WORDS: usize = ((HEAP_SIZE >> MIN_ORDER) * 2) / 64 + NORDERS;

struct FreeBlock {
    next: *mut FreeBlock,
    prev: *mut FreeBlock,
}

pub struct Buddy {
    base: usize,
    free: [*mut FreeBlock; NORDERS],
    /// Word offset of each order's bitmap inside `bits`.
    bit_base: [usize; NORDERS],
    bits: [u64; BITMAP_WORDS],
    allocated: usize,
    peak: usize,
}

unsafe impl Send for Buddy {}

impl Buddy {
    const fn new() -> Buddy {
        Buddy {
            base: 0,
            free: [null_mut(); NORDERS],
            bit_base: [0; NORDERS],
            bits: [0; BITMAP_WORDS],
            allocated: 0,
            peak: 0,
        }
    }

    /// Hand the region `[base, base + HEAP_SIZE)` to the allocator.
    /// `base` must be aligned to HEAP_SIZE so every block is naturally aligned.
    unsafe fn init(&mut self, base: usize) {
        assert!(base % HEAP_SIZE == 0, "heap base must be aligned to its size");
        self.base = base;
        let mut off = 0;
        for order in MIN_ORDER..NORDERS {
            self.bit_base[order] = off;
            off += ((HEAP_SIZE >> order) + 63) / 64;
        }
        assert!(off <= BITMAP_WORDS);
        self.push(MAX_ORDER, base);
    }

    fn bit(&self, order: usize, addr: usize) -> (usize, u64) {
        let idx = (addr - self.base) >> order;
        (self.bit_base[order] + idx / 64, 1u64 << (idx % 64))
    }

    fn is_free(&self, order: usize, addr: usize) -> bool {
        let (w, m) = self.bit(order, addr);
        self.bits[w] & m != 0
    }

    unsafe fn push(&mut self, order: usize, addr: usize) {
        let b = addr as *mut FreeBlock;
        (*b).prev = null_mut();
        (*b).next = self.free[order];
        if !self.free[order].is_null() {
            (*self.free[order]).prev = b;
        }
        self.free[order] = b;
        let (w, m) = self.bit(order, addr);
        self.bits[w] |= m;
    }

    unsafe fn remove(&mut self, order: usize, addr: usize) {
        let b = addr as *mut FreeBlock;
        if (*b).prev.is_null() {
            self.free[order] = (*b).next;
        } else {
            (*(*b).prev).next = (*b).next;
        }
        if !(*b).next.is_null() {
            (*(*b).next).prev = (*b).prev;
        }
        let (w, m) = self.bit(order, addr);
        self.bits[w] &= !m;
    }

    fn order_for(layout: &Layout) -> usize {
        let need = layout.size().max(layout.align()).max(1 << MIN_ORDER);
        need.next_power_of_two().trailing_zeros() as usize
    }

    unsafe fn alloc(&mut self, layout: Layout) -> *mut u8 {
        let order = Self::order_for(&layout);
        if order > MAX_ORDER {
            return null_mut();
        }
        let mut k = order;
        while k <= MAX_ORDER && self.free[k].is_null() {
            k += 1;
        }
        if k > MAX_ORDER {
            return null_mut();
        }
        let blk = self.free[k] as usize;
        self.remove(k, blk);
        // split down to the requested size, freeing the upper halves
        while k > order {
            k -= 1;
            self.push(k, blk + (1 << k));
        }
        self.allocated += 1 << order;
        self.peak = self.peak.max(self.allocated);
        blk as *mut u8
    }

    unsafe fn dealloc(&mut self, ptr: *mut u8, layout: Layout) {
        let mut order = Self::order_for(&layout);
        let mut blk = ptr as usize;
        assert!(
            blk >= self.base && blk < self.base + HEAP_SIZE,
            "heap: dealloc of {:#x} outside the heap",
            blk
        );
        if self.is_free(order, blk) {
            panic!("heap: double free of {:#x} ({} bytes)", blk, layout.size());
        }
        self.allocated -= 1 << order;
        while order < MAX_ORDER {
            let buddy = self.base + ((blk - self.base) ^ (1 << order));
            if !self.is_free(order, buddy) {
                break;
            }
            self.remove(order, buddy);
            blk = blk.min(buddy);
            order += 1;
        }
        self.push(order, blk);
    }
}

pub struct KernelHeap {
    inner: SpinLock<Buddy>,
}

unsafe impl GlobalAlloc for KernelHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.inner.lock().alloc(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.inner.lock().dealloc(ptr, layout)
    }
}

#[global_allocator]
static HEAP: KernelHeap = KernelHeap { inner: SpinLock::new("heap", Buddy::new()) };

/// Give the heap its memory: `[base, base + HEAP_SIZE)`.
pub unsafe fn init(base: usize) {
    HEAP.inner.lock().init(base);
}

/// (bytes allocated now, peak bytes allocated)
pub fn stats() -> (usize, usize) {
    let h = HEAP.inner.lock();
    (h.allocated, h.peak)
}
