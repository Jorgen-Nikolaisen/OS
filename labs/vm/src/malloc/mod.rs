//! Heap allocators (placeholder API; filled in during the Lab 2 phase).
use core::alloc::Layout;

/// Where an allocator gets raw memory from (in Niko OS: `sbrk`).
pub trait Heap {
    /// Make at least `bytes` more bytes available. Returns the start and
    /// length of the new memory, or None if out of memory.
    fn grow(&mut self, bytes: usize) -> Option<(usize, usize)>;
}

/// Statistics every allocator keeps.
#[derive(Clone, Copy, Debug, Default)]
pub struct AllocStats {
    pub bytes_in_use: usize,
    pub bytes_from_heap: usize,
    pub allocs: usize,
    pub frees: usize,
}

pub trait Allocator {
    unsafe fn alloc(&mut self, layout: Layout) -> *mut u8;
    unsafe fn dealloc(&mut self, ptr: *mut u8, layout: Layout);
    fn stats(&self) -> AllocStats;
}

pub mod bump;
pub mod freelist;
