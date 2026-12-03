//! Lab 2, tier 1: the free-list allocator.   cargo test --test malloc

use std::alloc::Layout;
use vm::malloc::freelist::{FreeList, CHUNK, MIN_BLOCK};
use vm::malloc::{Allocator, Heap};

/// A heap in a big host buffer that grows like sbrk.
struct TestHeap {
    base: usize,
    used: usize,
    cap: usize,
    _mem: Vec<u128>,
}

impl TestHeap {
    fn new(cap: usize) -> TestHeap {
        let mem = vec![0u128; cap / 16];
        TestHeap { base: mem.as_ptr() as usize, used: 0, cap, _mem: mem }
    }
}

impl Heap for TestHeap {
    fn grow(&mut self, bytes: usize) -> Option<(usize, usize)> {
        if self.used + bytes > self.cap {
            return None;
        }
        let start = self.base + self.used;
        self.used += bytes;
        Some((start, bytes))
    }
}

fn new_alloc() -> FreeList<TestHeap> {
    FreeList::new(TestHeap::new(64 << 20))
}

fn lay(size: usize, align: usize) -> Layout {
    Layout::from_size_align(size, align).unwrap()
}

#[test]
fn alloc_write_free() {
    let mut a = new_alloc();
    unsafe {
        let p = a.alloc(lay(100, 8));
        assert!(!p.is_null());
        std::ptr::write_bytes(p, 0xab, 100);
        a.dealloc(p, lay(100, 8));
    }
    let s = a.stats();
    assert_eq!((s.allocs, s.frees, s.bytes_in_use), (1, 1, 0));
}

#[test]
fn allocations_never_overlap() {
    let mut a = new_alloc();
    let mut live: Vec<(usize, usize)> = Vec::new();
    unsafe {
        for i in 1..400usize {
            let size = (i * 37) % 700 + 1;
            let p = a.alloc(lay(size, 8)) as usize;
            assert!(p != 0);
            for &(q, n) in &live {
                assert!(p + size <= q || q + n <= p, "allocation {:#x}+{} overlaps {:#x}+{}", p, size, q, n);
            }
            live.push((p, size));
        }
    }
}

#[test]
fn alignment_is_respected() {
    let mut a = new_alloc();
    unsafe {
        for &align in &[1usize, 2, 8, 16, 32, 64, 256, 4096] {
            for &size in &[1usize, 7, 100, 5000] {
                let p = a.alloc(lay(size, align));
                assert!(!p.is_null());
                assert_eq!(p as usize % align.max(16), 0, "size {} align {}", size, align);
                std::ptr::write_bytes(p, 1, size);
                a.dealloc(p, lay(size, align));
            }
        }
    }
}

#[test]
fn freed_memory_is_reused() {
    let mut a = new_alloc();
    unsafe {
        let mut v = Vec::new();
        for _ in 0..1000 {
            v.push(a.alloc(lay(200, 8)));
        }
        let grown = a.stats().bytes_from_heap;
        for p in v.drain(..) {
            a.dealloc(p, lay(200, 8));
        }
        for _ in 0..10 {
            for _ in 0..1000 {
                v.push(a.alloc(lay(200, 8)));
            }
            for p in v.drain(..) {
                a.dealloc(p, lay(200, 8));
            }
        }
        assert_eq!(a.stats().bytes_from_heap, grown, "the heap grew although enough memory was free");
    }
}

#[test]
fn neighbours_are_coalesced() {
    let mut a = new_alloc();
    unsafe {
        let p1 = a.alloc(lay(1000, 16));
        let p2 = a.alloc(lay(1000, 16));
        let p3 = a.alloc(lay(1000, 16));
        let keep = a.alloc(lay(16, 16)); // keeps the rest of the chunk separate
        let before = a.free_blocks();
        a.dealloc(p1, lay(1000, 16));
        a.dealloc(p3, lay(1000, 16));
        a.dealloc(p2, lay(1000, 16)); // joins p1 and p3 into one block
        assert_eq!(a.free_blocks(), before + 1, "p1, p2 and p3 should merge into one free block");
        let grown = a.stats().bytes_from_heap;
        let big = a.alloc(lay(2900, 16));
        assert_eq!(big, p1, "a 2900-byte request should reuse the merged block at p1");
        assert_eq!(a.stats().bytes_from_heap, grown);
        a.dealloc(big, lay(2900, 16));
        a.dealloc(keep, lay(16, 16));
        assert_eq!(a.free_blocks(), 1, "everything free again: one block");
    }
}

#[test]
fn first_fit_and_splitting() {
    let mut a = new_alloc();
    unsafe {
        let p1 = a.alloc(lay(4000, 16));
        let _p2 = a.alloc(lay(16, 16));
        a.dealloc(p1, lay(4000, 16));
        // first fit: the hole at p1 is the first block big enough
        let q1 = a.alloc(lay(1000, 16));
        assert_eq!(q1, p1, "first fit should use the hole at the lowest address");
        // the rest of the hole was split off and is used next
        let q2 = a.alloc(lay(1000, 16));
        assert!((q2 as usize) > (q1 as usize) && (q2 as usize) < p1 as usize + 4000, "the remainder of the hole should be reused");
    }
}

#[test]
fn tiny_leftovers_are_not_split() {
    let mut a = new_alloc();
    unsafe {
        let p = a.alloc(lay(1000, 16));
        let _guard = a.alloc(lay(16, 16));
        a.dealloc(p, lay(1000, 16));
        let blocks = a.free_blocks();
        // almost the whole hole: the leftover would be < MIN_BLOCK
        let q = a.alloc(lay(1000 - (MIN_BLOCK - 16), 16));
        assert_eq!(q, p);
        assert_eq!(a.free_blocks(), blocks - 1, "a leftover smaller than MIN_BLOCK must not become a free block");
    }
}

#[test]
fn big_allocations_grow_the_heap() {
    let mut a = new_alloc();
    unsafe {
        let p = a.alloc(lay(3 * CHUNK, 16));
        assert!(!p.is_null());
        std::ptr::write_bytes(p, 7, 3 * CHUNK);
        assert!(a.stats().bytes_from_heap >= 3 * CHUNK);
        a.dealloc(p, lay(3 * CHUNK, 16));
    }
}

#[test]
fn out_of_memory_returns_null() {
    let mut a = FreeList::new(TestHeap::new(1 << 20));
    unsafe {
        assert!(a.alloc(lay(4 << 20, 16)).is_null());
        assert!(!a.alloc(lay(100, 16)).is_null(), "small allocations still work");
    }
}

#[test]
fn random_stress_with_checksums() {
    let mut a = new_alloc();
    let mut rng = 0x1234_5678u64;
    let mut next = move || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    // between 50 and 150 live blocks of 1..3000 bytes, random alignments
    let mut live: Vec<(*mut u8, usize, u8)> = Vec::new();
    let mut peak = 0;
    unsafe {
        for i in 0..20_000 {
            let grow = live.len() < 50 || (live.len() < 150 && next() % 2 == 0);
            if grow {
                let size = (next() % 3000) as usize + 1;
                let align = 1usize << (next() % 7);
                let p = a.alloc(lay(size, align));
                assert!(!p.is_null());
                assert_eq!(p as usize % align, 0);
                let tag = (i % 251) as u8;
                std::ptr::write_bytes(p, tag, size);
                live.push((p, size, tag));
            } else {
                let k = (next() as usize) % live.len();
                let (p, size, tag) = live.swap_remove(k);
                for j in 0..size {
                    assert_eq!(*p.add(j), tag, "allocation corrupted (byte {} of {})", j, size);
                }
                a.dealloc(p, lay(size, 1));
            }
            peak = peak.max(a.stats().bytes_in_use);
        }
        for (p, size, _) in live.drain(..) {
            a.dealloc(p, lay(size, 1));
        }
    }
    let s = a.stats();
    assert_eq!(s.bytes_in_use, 0);
    assert_eq!(a.free_blocks(), 1, "after freeing everything the heap should be one free block");
    assert!(
        s.bytes_from_heap <= 4 * peak,
        "took {} bytes from the heap for at most {} bytes live: freed memory is not being reused",
        s.bytes_from_heap,
        peak
    );
}
