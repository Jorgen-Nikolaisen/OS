//! Lab 2, tier 2: lazy heap allocation.
//!
//! With `vm.lazy` on, `sbrk` only moves the program break; the pages are
//! allocated here, the first time the program (or the kernel, in
//! `copy_in`/`copy_out`) touches them. A program that allocates a huge heap
//! but only uses a little of it then only costs what it uses.
#![allow(dead_code)] // (helpers for the labs; the student stubs do not use them all)

use super::pagetable::{PTE_R, PTE_W};
use super::uvm::AddressSpace;
use abi::Errno;

/// `page` (page aligned) lies inside the heap but is not mapped yet:
/// back it with a fresh zero-filled frame, readable and writable.
pub fn alloc_page(mm: &mut AddressSpace, page: usize) -> Result<(), Errno> {
    // BEGIN SOLUTION
    mm.map_zeroed_page(page, PTE_R | PTE_W)?;
    Ok(())
    // END SOLUTION
    // STUDENT: let _ = (mm, page, PTE_R, PTE_W);
    // STUDENT: todo!("Lab 2 tier 2: allocate and map a zeroed page for the heap")
}
