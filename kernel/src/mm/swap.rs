//! Lab 2, tier 4: swapping.
//!
//! With `vm.swap`, a process can be limited to a number of resident pages
//! with `set_rss_limit(pages)` (like a memory cgroup). When it needs one more
//! page while at its limit, one of its resident pages is *evicted*: written
//! to the swap disk (the second virtio disk, `target/swap.img`) and
//! unmapped. Touching the page later page-faults, and the fault handler
//! *swaps it in* again. The program never notices - except that it is
//! slower.
//!
//! A swapped-out page keeps its PTE, but with V clear (so the hardware
//! faults) and the software bit `PTE_SWAPPED` set. The PPN field, which
//! would hold the frame number, holds the swap slot instead:
//!
//! ```text
//!  53                   10  9   8  7 6 5  4   3   2   1   0
//! [   swap slot number   ][ S | C |0 0 0| U | X | W | R | V=0 ]
//! ```
//!
//! The *replacement policy* (`vm.policy=fifo|clock|lru`, implemented in
//! `labs/vm/src/replace/`) keeps track of the resident pages of every
//! limited address space and chooses victims.
//!
//! ## What you write (tier 4)
//!
//! * [`evict`]: ask the policy for a victim, giving it a `referenced`
//!   callback that reads **and clears** the victim candidate's accessed bit
//!   (`PTE_A`); write the page to a fresh slot; turn the PTE into a swapped
//!   PTE ([`swapped_pte`]); flush the TLB (`mm.flush_tlb()`) *before* the
//!   frame is written out and freed, so no thread can still write to it;
//!   free the frame (`pmm::free`); update `resident` and `swap_outs`.
//! * [`swap_in`]: make room first ([`make_room`]), allocate a frame, read the
//!   slot into it, map it with the old permissions (plus `PTE_V | PTE_A`),
//!   free the slot, update `resident` and `swap_ins`, and tell the policy
//!   ([`note_mapped`]).
//!
//! Everything else is given: the slot allocator (slots are reference
//! counted because a forked child shares its parent's swapped-out pages),
//! disk I/O, the policy bookkeeping, fork and the RSS limit itself.
//!
//! Locking: all of this runs with the address space's sleep lock held
//! (`p.mm.lock()`), so other threads of the process wait while a page is in
//! transit. Disk I/O sleeps, so never call these with a spinlock held.
#![allow(dead_code)] // (helpers for the labs; the student stubs do not use them all)

use super::addr::PAGE_SIZE;
use super::layout::{USER_ROOT_END, USER_ROOT_FIRST};
use super::pagetable::*;
#[allow(unused_imports)]
use super::pmm;
use super::uvm::{features, AddressSpace};
use crate::drivers::virtio_blk;
use crate::sync::SpinLock;
use abi::Errno;
use alloc::boxed::Box;
use alloc::vec::Vec;
use vm::replace::{Page, Replacer};

/// The swap disk (virtio disk 1; disk 0 holds the file system).
pub const SWAP_DISK: usize = 1;
/// Sectors per page-sized slot.
const SECTORS_PER_SLOT: u64 = (PAGE_SIZE / 512) as u64;
/// At most this many slots are used (32 MiB of swap).
pub const MAX_SLOTS: usize = 8192;
/// Smaller limits could livelock: a single instruction may need a few pages
/// (code, stack, data) to be resident at the same time.
pub const MIN_RSS_LIMIT: usize = 8;
/// PTE flags that survive being swapped out.
const KEPT_FLAGS: u64 = PTE_R | PTE_W | PTE_X | PTE_U | PTE_COW;

// ---------------------------------------------------------------------------
// Swap slots (given)

struct Slots {
    /// Reference count of each slot (0 = free).
    refs: [u8; MAX_SLOTS],
    /// Number of usable slots (0 if there is no swap disk).
    total: usize,
    used: usize,
    /// Where to start looking for a free slot.
    next: usize,
}

static SLOTS: SpinLock<Slots> =
    SpinLock::new("swap", Slots { refs: [0; MAX_SLOTS], total: 0, used: 0, next: 0 });

/// Called once at boot, after the disks have been found.
pub fn init() {
    let total = if virtio_blk::present(SWAP_DISK) {
        ((virtio_blk::capacity_bytes(SWAP_DISK) / PAGE_SIZE as u64) as usize).min(MAX_SLOTS)
    } else {
        0
    };
    SLOTS.lock().total = total;
    if features().swap {
        if total == 0 {
            crate::log_warn!("swap", "vm.swap is on but there is no swap disk");
        } else {
            crate::log_info!("swap", "{} swap slots ({} KiB), policy {}", total, total * PAGE_SIZE / 1024, features().policy);
        }
    }
}

/// Is there a swap disk?
pub fn available() -> bool {
    SLOTS.lock().total > 0
}

/// (slots in use, slots in total)
pub fn slot_stats() -> (usize, usize) {
    let s = SLOTS.lock();
    (s.used, s.total)
}

/// A free slot, with reference count 1.
pub fn alloc_slot() -> Option<usize> {
    let mut s = SLOTS.lock();
    let total = s.total;
    for k in 0..total {
        let i = (s.next + k) % total;
        if s.refs[i] == 0 {
            s.refs[i] = 1;
            s.used += 1;
            s.next = (i + 1) % total;
            return Some(i);
        }
    }
    None
}

/// One more page table refers to `slot` (fork).
pub fn dup_slot(slot: usize) {
    let mut s = SLOTS.lock();
    assert!(s.refs[slot] > 0 && s.refs[slot] < u8::MAX, "swap: dup of slot {} with refcount {}", slot, s.refs[slot]);
    s.refs[slot] += 1;
}

/// Drop a reference to `slot`; it becomes free when the last one is gone.
pub fn free_slot(slot: usize) {
    let mut s = SLOTS.lock();
    assert!(slot < s.total && s.refs[slot] > 0, "swap: free of free slot {}", slot);
    s.refs[slot] -= 1;
    if s.refs[slot] == 0 {
        s.used -= 1;
    }
}

/// Write the page at physical address `frame` to `slot`. Sleeps.
pub fn write_slot(slot: usize, frame: usize) {
    let buf = unsafe { core::slice::from_raw_parts_mut(frame as *mut u8, PAGE_SIZE) };
    virtio_blk::rw(SWAP_DISK, slot as u64 * SECTORS_PER_SLOT, buf, true);
}

/// Read `slot` into the page at physical address `frame`. Sleeps.
pub fn read_slot(slot: usize, frame: usize) {
    let buf = unsafe { core::slice::from_raw_parts_mut(frame as *mut u8, PAGE_SIZE) };
    virtio_blk::rw(SWAP_DISK, slot as u64 * SECTORS_PER_SLOT, buf, false);
}

/// The PTE of a page that is swapped out to `slot` and had `flags`.
pub fn swapped_pte(slot: usize, flags: u64) -> Pte {
    Pte::new(slot * PAGE_SIZE, (flags & KEPT_FLAGS) | PTE_SWAPPED)
}

/// The slot a swapped PTE points to.
pub fn slot_of(pte: Pte) -> usize {
    debug_assert!(!pte.is_valid() && pte.has(PTE_SWAPPED));
    pte.ppn() as usize
}

/// A swapped PTE is going away (unmap, exit).
pub fn free_slot_of(pte: Pte) {
    free_slot(slot_of(pte));
}

// ---------------------------------------------------------------------------
// Policy bookkeeping (given)

/// Per address space: the replacement policy and what it knows. Only
/// address spaces with an RSS limit have one.
pub struct SwapState {
    pub policy: Box<dyn Replacer>,
}

impl SwapState {
    fn new() -> SwapState {
        let name = features().policy;
        let policy = vm::replace::by_name(name).unwrap_or_else(|| panic!("unknown vm.policy '{}'", name));
        SwapState { policy }
    }
}

/// Start tracking the resident pages of `mm`.
fn start_tracking(mm: &mut AddressSpace) {
    let mut st = SwapState::new();
    mm.pt.for_each_leaf(USER_ROOT_FIRST, USER_ROOT_END, |va, pte| {
        if pte.is_valid() {
            st.policy.insert(va as Page);
        }
    });
    mm.swap_state = Some(st);
}

/// `va` was just mapped in `mm`.
pub fn note_mapped(mm: &mut AddressSpace, va: usize) {
    if let Some(st) = mm.swap_state.as_mut() {
        st.policy.insert(va as Page);
    }
}

/// `va` was unmapped from `mm` (not evicted: `victim` already forgot it).
pub fn note_unmapped(mm: &mut AddressSpace, va: usize) {
    if let Some(st) = mm.swap_state.as_mut() {
        st.policy.remove(va as Page);
    }
}

/// `set_rss_limit(pages)`; 0 removes the limit.
pub fn set_rss_limit(mm: &mut AddressSpace, pages: usize) -> Result<(), Errno> {
    if pages == 0 {
        mm.rss_limit = 0;
        mm.swap_state = None; // swapped-out pages come back on demand
        return Ok(());
    }
    if pages < MIN_RSS_LIMIT {
        return Err(Errno::EINVAL);
    }
    if !available() {
        return Err(Errno::ENODEV);
    }
    mm.rss_limit = pages;
    if mm.swap_state.is_none() {
        start_tracking(mm);
    }
    enforce_limit(mm)
}

/// Evict pages until `mm` is within its limit.
pub fn enforce_limit(mm: &mut AddressSpace) -> Result<(), Errno> {
    while mm.swap_state.is_some() && mm.resident > mm.rss_limit {
        evict(mm)?;
    }
    Ok(())
}

/// Called before `mm` maps one more page: evict if it is at its limit.
/// (An address space has a `swap_state` exactly when it has a limit.)
pub fn make_room(mm: &mut AddressSpace) -> Result<(), Errno> {
    while mm.swap_state.is_some() && mm.resident >= mm.rss_limit {
        evict(mm)?;
    }
    Ok(())
}

/// Fork: the child refers to the same slots as the parent for the pages
/// that are swapped out (whoever swaps a page in first gets a private copy
/// and drops its reference), and gets its own policy state.
pub fn fork(parent: &mut AddressSpace, child: &mut AddressSpace) -> Result<(), Errno> {
    let mut swapped = Vec::new();
    parent.pt.for_each_leaf(USER_ROOT_FIRST, USER_ROOT_END, |va, pte| {
        if !pte.is_valid() && pte.has(PTE_SWAPPED) {
            swapped.push((va, *pte));
        }
    });
    for (va, pte) in swapped {
        let e = child.pt.walk(va, true).ok_or(Errno::ENOMEM)?;
        dup_slot(slot_of(pte));
        *e = pte;
    }
    if parent.swap_state.is_some() {
        start_tracking(child);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tier 4: eviction and swap-in

/// Evict one resident page of `mm`, chosen by its replacement policy.
pub fn evict(mm: &mut AddressSpace) -> Result<(), Errno> {
    // BEGIN SOLUTION
    let pt = mm.pt;
    let st = mm.swap_state.as_mut().ok_or(Errno::ENOMEM)?;
    // The policy may look at (and clear) accessed bits of candidates.
    let victim = st.policy.victim(&mut |page| match pt.walk(page as usize, false) {
        Some(pte) if pte.is_valid() && pte.has(PTE_A) => {
            pte.clear_flags(PTE_A);
            true
        }
        _ => false,
    });
    let va = victim.ok_or(Errno::ENOMEM)? as usize;
    let pte = match pt.walk(va, false) {
        Some(p) if p.is_valid() => p,
        _ => panic!("swap: the {} policy chose page {:#x}, which is not resident", st.policy.name(), va),
    };
    let slot = match alloc_slot() {
        Some(s) => s,
        None => {
            st.policy.insert(va as Page); // still resident
            return Err(Errno::ENOMEM);
        }
    };
    let old = *pte;
    *pte = swapped_pte(slot, old.flags());
    // From now on no hart may use the old translation (this also makes
    // later accesses to pages whose accessed bit we cleared set it again).
    mm.flush_tlb();
    write_slot(slot, old.pa());
    pmm::free(old.pa());
    mm.resident -= 1;
    mm.swap_outs += 1;
    Ok(())
    // END SOLUTION
    // STUDENT: let _ = (mm, PTE_A, swapped_pte as fn(usize, u64) -> Pte);
    // STUDENT: todo!("Lab 2 tier 4: evict a page (see the comment at the top of swap.rs)")
}

/// `page` (page aligned) is swapped out in `mm`: bring it back in.
pub fn swap_in(mm: &mut AddressSpace, page: usize) -> Result<(), Errno> {
    // BEGIN SOLUTION
    let pte = mm.pt.lookup(page).ok_or(Errno::EFAULT)?;
    if pte.is_valid() || !pte.has(PTE_SWAPPED) {
        return Err(Errno::EFAULT);
    }
    make_room(mm)?;
    let frame = pmm::alloc().ok_or(Errno::ENOMEM)?;
    let slot = slot_of(pte);
    read_slot(slot, frame);
    let e = mm.pt.walk(page, false).ok_or(Errno::EFAULT)?;
    *e = Pte::new(frame, (pte.flags() & !PTE_SWAPPED) | PTE_V | PTE_A);
    free_slot(slot);
    mm.resident += 1;
    mm.swap_ins += 1;
    note_mapped(mm, page);
    // (implementations may cache invalid entries)
    crate::riscv::sfence_vma();
    Ok(())
    // END SOLUTION
    // STUDENT: let _ = (mm, page, read_slot as fn(usize, usize));
    // STUDENT: todo!("Lab 2 tier 4: swap a page in (see the comment at the top of swap.rs)")
}
