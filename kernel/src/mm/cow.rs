//! Lab 2, tier 3: copy-on-write fork.
//!
//! With `vm.cow` on, fork does not copy memory. Parent and child share every
//! frame; writable pages are made read-only in *both* page tables and marked
//! with the software bit `PTE_COW`. The first write to such a page faults,
//! and only then is the page copied (or, if no one else shares it any more,
//! simply made writable again). Frame reference counts (`pmm::incref`,
//! `pmm::refcount`, `pmm::free`) track how many page tables share a frame.
#![allow(dead_code)] // (helpers for the labs; the student stubs do not use them all)

use super::addr::PAGE_SIZE;
#[allow(unused_imports)]
use super::layout::{USER_ROOT_END, USER_ROOT_FIRST};
use super::pagetable::*;
#[allow(unused_imports)]
use super::pmm;
use super::uvm::AddressSpace;
use abi::Errno;
use alloc::vec::Vec;

/// Fork: make `child` share all of `parent`'s pages, copy-on-write.
pub fn share_for_fork(parent: &mut AddressSpace, child: &mut AddressSpace) -> Result<(), Errno> {
    // BEGIN SOLUTION
    let mut pages = Vec::new();
    parent.pt.for_each_leaf(USER_ROOT_FIRST, USER_ROOT_END, |va, pte| {
        if pte.is_valid() {
            if pte.has(PTE_W) {
                // writable -> read-only + COW in the parent too
                pte.clear_flags(PTE_W);
                pte.set_flags(PTE_COW);
            }
            pages.push((va, *pte));
        }
    });
    // stale writable TLB entries for the parent must go
    parent.flush_tlb();
    for (va, pte) in pages {
        pmm::incref(pte.pa());
        if let Err(e) = child.pt.map_page(va, pte.pa(), pte.flags() & !PTE_V) {
            pmm::free(pte.pa());
            return Err(e);
        }
        child.resident += 1;
    }
    Ok(())
    // END SOLUTION
    // STUDENT: let _ = (parent, child, PAGE_SIZE, Vec::<u8>::new());
    // STUDENT: todo!("Lab 2 tier 3: share the parent's pages copy-on-write")
}

/// A write hit the COW page at `page`: give this address space its own,
/// writable copy (or reuse the frame if nobody else shares it any more).
pub fn break_cow(mm: &mut AddressSpace, page: usize) -> Result<(), Errno> {
    // BEGIN SOLUTION
    let pte = mm.pt.walk(page, false).ok_or(Errno::EFAULT)?;
    if !pte.is_valid() || !pte.has(PTE_COW) {
        return Err(Errno::EFAULT);
    }
    let old = pte.pa();
    let flags = (pte.flags() & !(PTE_COW | PTE_V)) | PTE_W | PTE_D | PTE_A;
    if pmm::refcount(old) == 1 {
        // We are the only user left: no need to copy.
        *pte = Pte::new(old, flags | PTE_V);
    } else {
        let new = pmm::alloc().ok_or(Errno::ENOMEM)?;
        unsafe { core::ptr::copy_nonoverlapping(old as *const u8, new as *mut u8, PAGE_SIZE) };
        *pte = Pte::new(new, flags | PTE_V);
        pmm::free(old);
    }
    mm.flush_tlb();
    Ok(())
    // END SOLUTION
    // STUDENT: let _ = (mm, page, Pte::empty());
    // STUDENT: todo!("Lab 2 tier 3: copy the page (or reuse it) and make it writable")
}
