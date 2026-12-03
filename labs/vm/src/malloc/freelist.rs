//! Tier 1: a free-list allocator (OSTEP chapter 17).
//!
//! Unlike the bump allocator, this one reuses freed memory. It keeps a list
//! of free blocks, sorted by address:
//!
//! ```text
//!  every block:  [ size | next ][ ... ]          (16-byte header)
//!  a free block:   size = block size, next = next free block (or null)
//!  a used block:   size = block size; the word just before the payload
//!                  holds the address of the block's header
//! ```
//!
//! * **alloc** walks the free list and takes the *first* block big enough
//!   (first fit). If what is left over is at least `MIN_BLOCK` bytes it is
//!   *split off* as a new free block; otherwise the whole block is used.
//!   If no block fits, ask the heap for more memory (at least `CHUNK`
//!   bytes), add it to the free list, and try again.
//! * **dealloc** puts the block back into the list at its address and
//!   *coalesces* it with the free neighbours directly before and after it.
//! * Payloads are aligned to `max(layout.align(), 16)`; block sizes are
//!   multiples of 16.
//!
//! The tests check reuse (freed memory is handed out again instead of
//! growing the heap), splitting, coalescing, alignment and that live
//! allocations never overlap.

use super::{AllocStats, Allocator, Heap};
use core::alloc::Layout;
#[allow(unused_imports)]
use core::ptr::null_mut;

/// Size of a block header.
pub const HEADER: usize = 16;
/// Smaller leftovers are not split off.
pub const MIN_BLOCK: usize = 32;
/// Grow the heap by at least this much.
pub const CHUNK: usize = 64 * 1024;

#[repr(C)]
struct Header {
    size: usize,
    next: *mut Header,
}

#[allow(dead_code)]
const fn align_up(x: usize, a: usize) -> usize {
    (x + a - 1) & !(a - 1)
}

pub struct FreeList<H: Heap> {
    heap: H,
    head: *mut Header,
    stats: AllocStats,
}

unsafe impl<H: Heap + Send> Send for FreeList<H> {}

impl<H: Heap> FreeList<H> {
    pub const fn new(heap: H) -> Self {
        FreeList { heap, head: core::ptr::null_mut(), stats: AllocStats { bytes_in_use: 0, bytes_from_heap: 0, allocs: 0, frees: 0 } }
    }

    /// Number of blocks on the free list.
    pub fn free_blocks(&self) -> usize {
        let mut n = 0;
        let mut b = self.head;
        while !b.is_null() {
            n += 1;
            b = unsafe { (*b).next };
        }
        n
    }

    /// Total bytes in free blocks (headers included).
    pub fn free_bytes(&self) -> usize {
        let mut n = 0;
        let mut b = self.head;
        while !b.is_null() {
            unsafe {
                n += (*b).size;
                b = (*b).next;
            }
        }
        n
    }

    /// Insert the free block `b` (with `(*b).size` set) into the address
    /// ordered list, merging it with adjacent free blocks.
    unsafe fn insert_free(&mut self, b: *mut Header) {
        // BEGIN SOLUTION
        let addr = b as usize;
        let mut prev: *mut Header = null_mut();
        let mut cur = self.head;
        while !cur.is_null() && (cur as usize) < addr {
            prev = cur;
            cur = (*cur).next;
        }
        if cur == b {
            panic!("freelist: double free of block {:#x}", addr);
        }
        // merge with the following block?
        if !cur.is_null() && addr + (*b).size == cur as usize {
            (*b).size += (*cur).size;
            (*b).next = (*cur).next;
        } else {
            (*b).next = cur;
        }
        // merge with the preceding block?
        if !prev.is_null() && prev as usize + (*prev).size == addr {
            (*prev).size += (*b).size;
            (*prev).next = (*b).next;
        } else if prev.is_null() {
            self.head = b;
        } else {
            (*prev).next = b;
        }
        // END SOLUTION
        // STUDENT: let _ = b;
        // STUDENT: todo!("freelist: insert a free block and coalesce")
    }

    /// Get more memory from the heap and put it on the free list.
    unsafe fn grow(&mut self, need: usize) -> bool {
        let want = align_up(need.max(CHUNK), 4096);
        let (start, len) = match self.heap.grow(want) {
            Some(r) => r,
            None => return false,
        };
        let s = align_up(start, 16);
        let len = (len - (s - start)) & !15;
        if len < MIN_BLOCK {
            return false;
        }
        self.stats.bytes_from_heap += len;
        let b = s as *mut Header;
        (*b).size = len;
        (*b).next = null_mut();
        self.insert_free(b);
        true
    }
}

impl<H: Heap> Allocator for FreeList<H> {
    unsafe fn alloc(&mut self, layout: Layout) -> *mut u8 {
        // BEGIN SOLUTION
        let align = layout.align().max(16);
        let size = layout.size().max(1);
        // worst case: header, padding for alignment, payload
        let need = align_up(HEADER + (align - 16) + size, 16).max(MIN_BLOCK);
        for _attempt in 0..2 {
            let mut prev: *mut Header = null_mut();
            let mut cur = self.head;
            while !cur.is_null() {
                let start = cur as usize;
                let payload = align_up(start + HEADER, align);
                let used = align_up(payload + size - start, 16).max(MIN_BLOCK);
                if (*cur).size >= used {
                    let next = (*cur).next;
                    let rest = (*cur).size - used;
                    let follow = if rest >= MIN_BLOCK {
                        let nb = (start + used) as *mut Header;
                        (*nb).size = rest;
                        (*nb).next = next;
                        (*cur).size = used;
                        nb
                    } else {
                        next
                    };
                    if prev.is_null() {
                        self.head = follow;
                    } else {
                        (*prev).next = follow;
                    }
                    // remember where the block starts
                    *((payload - 8) as *mut usize) = start;
                    self.stats.allocs += 1;
                    self.stats.bytes_in_use += layout.size();
                    return payload as *mut u8;
                }
                prev = cur;
                cur = (*cur).next;
            }
            if !self.grow(need) {
                return null_mut();
            }
        }
        null_mut()
        // END SOLUTION
        // STUDENT: let _ = (layout, HEADER);
        // STUDENT: todo!("freelist: alloc (first fit, split, grow)")
    }

    unsafe fn dealloc(&mut self, ptr: *mut u8, layout: Layout) {
        // BEGIN SOLUTION
        let start = *((ptr as usize - 8) as *const usize);
        let b = start as *mut Header;
        self.stats.frees += 1;
        self.stats.bytes_in_use -= layout.size();
        self.insert_free(b);
        // END SOLUTION
        // STUDENT: let _ = (ptr, layout);
        // STUDENT: todo!("freelist: dealloc (find the header, insert, coalesce)")
    }

    fn stats(&self) -> AllocStats {
        self.stats
    }
}
