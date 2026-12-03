//! Physical memory manager: a free-list frame allocator.
//!
//! Free 4 KiB frames are threaded into a singly linked list through their
//! own first word (the memory is unused anyway). Allocation and freeing are
//! O(1) and LIFO: the most recently freed frame is handed out next.
//!
//! Every frame also has a reference count, so a frame can be shared by
//! several page tables (copy-on-write fork, Lab 2): `free()` only returns
//! the frame to the list when the last reference goes away.

use super::addr::{align_down, align_up};
use crate::sync::{Once, SpinLock};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU16, Ordering};

pub const PAGE_SIZE: usize = 4096;

/// Fill freed / freshly allocated frames with junk so that use-after-free
/// and reading uninitialised memory show up quickly.
const POISON_FREE: u8 = 0x5a;
const POISON_ALLOC: u8 = 0xa5;

struct FreeNode {
    next: *mut FreeNode,
}

pub struct FrameAllocator {
    free_list: *mut FreeNode,
    free: usize,
    total: usize,
}

unsafe impl Send for FrameAllocator {}

impl FrameAllocator {
    pub const fn new() -> Self {
        FrameAllocator { free_list: core::ptr::null_mut(), free: 0, total: 0 }
    }

    /// Add the frames in `[start, end)` to the allocator.
    pub unsafe fn add_range(&mut self, start: usize, end: usize) {
        let mut addr = align_up(start, PAGE_SIZE);
        let end = align_down(end, PAGE_SIZE);
        while addr + PAGE_SIZE <= end {
            self.push(addr);
            self.total += 1;
            addr += PAGE_SIZE;
        }
    }

    unsafe fn push(&mut self, addr: usize) {
        debug_assert_eq!(addr % PAGE_SIZE, 0, "freed frame must be page aligned");
        let node = addr as *mut FreeNode;
        (*node).next = self.free_list;
        self.free_list = node;
        self.free += 1;
    }

    fn pop(&mut self) -> Option<usize> {
        let node = self.free_list;
        if node.is_null() {
            return None;
        }
        unsafe { self.free_list = (*node).next };
        self.free -= 1;
        Some(node as usize)
    }

    pub fn free_count(&self) -> usize {
        self.free
    }

    pub fn total_count(&self) -> usize {
        self.total
    }
}

static PMM: SpinLock<FrameAllocator> = SpinLock::new("pmm", FrameAllocator::new());

struct RefTable {
    base: usize,
    counts: Vec<AtomicU16>,
}

static REFS: Once<RefTable> = Once::new();

fn refcell(pa: usize) -> &'static AtomicU16 {
    let t = &*REFS;
    let idx = (pa - t.base) / PAGE_SIZE;
    match t.counts.get(idx) {
        Some(c) => c,
        None => panic!("pmm: {:#x} is not a managed frame", pa),
    }
}

/// Is `pa` a frame managed by this allocator?
#[allow(dead_code)]
pub fn is_managed(pa: usize) -> bool {
    match REFS.get() {
        Some(t) => pa >= t.base && (pa - t.base) / PAGE_SIZE < t.counts.len(),
        None => false,
    }
}

/// Initialise with all RAM in `[ram_start, ram_end)` except `reserved` ranges.
/// Needs the kernel heap (for the reference-count table).
pub fn init(ram_start: usize, ram_end: usize, reserved: &[(usize, usize)]) {
    let nframes = (ram_end - ram_start) / PAGE_SIZE;
    let mut counts = Vec::with_capacity(nframes);
    for _ in 0..nframes {
        counts.push(AtomicU16::new(0));
    }
    REFS.set(RefTable { base: ram_start, counts });

    // Free ranges = RAM minus the reserved ranges (sorted, non-overlapping).
    let mut pmm = PMM.lock();
    let mut cur = ram_start;
    let mut sorted: Vec<(usize, usize)> = reserved.to_vec();
    sorted.sort();
    for (lo, hi) in sorted {
        if lo > cur {
            unsafe { pmm.add_range(cur, lo.min(ram_end)) };
        }
        cur = cur.max(hi);
    }
    if cur < ram_end {
        unsafe { pmm.add_range(cur, ram_end) };
    }
}

/// Allocate one frame (contents undefined). Returns its physical address.
pub fn alloc() -> Option<usize> {
    let pa = PMM.lock().pop()?;
    let rc = refcell(pa);
    if rc.load(Ordering::Relaxed) != 0 {
        panic!("pmm: frame {:#x} on the free list has refcount {}", pa, rc.load(Ordering::Relaxed));
    }
    rc.store(1, Ordering::Relaxed);
    if cfg!(debug_assertions) {
        unsafe { core::ptr::write_bytes(pa as *mut u8, POISON_ALLOC, PAGE_SIZE) };
    }
    Some(pa)
}

/// Allocate one zero-filled frame.
pub fn alloc_zeroed() -> Option<usize> {
    let pa = alloc()?;
    unsafe { core::ptr::write_bytes(pa as *mut u8, 0, PAGE_SIZE) };
    Some(pa)
}

/// Drop one reference to frame `pa`; it is freed when the count reaches 0.
pub fn free(pa: usize) {
    assert!(pa % PAGE_SIZE == 0, "pmm::free({:#x}): not page aligned", pa);
    let rc = refcell(pa);
    let old = rc.fetch_sub(1, Ordering::AcqRel);
    if old == 0 {
        panic!("pmm::free({:#x}): frame is already free (double free)", pa);
    }
    if old == 1 {
        if cfg!(debug_assertions) {
            unsafe { core::ptr::write_bytes(pa as *mut u8, POISON_FREE, PAGE_SIZE) };
        }
        unsafe { PMM.lock().push(pa) };
    }
}

/// Add a reference to an allocated frame (it is now shared).
pub fn incref(pa: usize) {
    let old = refcell(pa).fetch_add(1, Ordering::AcqRel);
    assert!(old > 0, "pmm::incref({:#x}): frame is free", pa);
}

/// Current number of references to frame `pa`.
pub fn refcount(pa: usize) -> u16 {
    refcell(pa).load(Ordering::Acquire)
}

/// (free frames, total frames)
pub fn stats() -> (usize, usize) {
    let p = PMM.lock();
    (p.free_count(), p.total_count())
}

pub fn free_frames() -> usize {
    PMM.lock().free_count()
}
