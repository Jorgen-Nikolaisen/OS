//! Lab 2, tier 1: looking at page tables.
//!
//! `vmprint` writes a dump of the user half of a page table to `out`, one
//! line per valid entry, indented by level, in exactly this format (the
//! tests parse it):
//!
//! ```text
//! page table 0x87f9c000
//!  ..[4] va 0x100000000 -> table 0x87f99000
//!  .. ..[0] va 0x100000000 -> table 0x87f98000
//!  .. .. ..[0] va 0x100000000 -> pa 0x87f97000 r-xua-
//!  .. .. ..[1] va 0x100001000 -> pa 0x87f96000 r-xua-
//! ```
//!
//! * `[i]` is the index of the entry in its table, `va` the first virtual
//!   address it covers, and for leaves `pa` the frame plus the flags
//!   `rwxuad` (read, write, execute, user, accessed, dirty; `-` if clear).
//! * Only root entries `USER_ROOT_FIRST..USER_ROOT_END` (user space) are
//!   printed: the kernel half is the same in every process.
//! * Invalid entries are skipped (also swapped-out pages, Lab 2 tier 4).
//!
//! Write lines with `writeln!(out, "...", ...)`; ignore its result
//! (`let _ = writeln!(...)`). User programs get the text with the `vmprint`
//! system call: `user_lib::process::vmprint_string()`.
//!
//! `va2pa` translates a user virtual address by walking the three levels
//! yourself (do not use `PageTable::translate`/`walk`/`lookup`). It returns
//! `None` unless the leaf entry is valid and user-accessible.
//!
//! Useful: `pt.root()`, `pt.root_entry(i)`, `Pte::{is_valid, is_leaf, pa,
//! flags, has}`, `layout::{USER_ROOT_FIRST, USER_ROOT_END, is_user_addr}`,
//! `addr::vpn`. A table at physical address `pa` can be read with
//! `table(pa)`, because the kernel identity-maps RAM.
#![allow(dead_code)] // (helpers for the labs; the student stubs do not use them all)

#[allow(unused_imports)]
use super::addr::{vpn, PAGE_SIZE};
#[allow(unused_imports)]
use super::layout::{USER_ROOT_END, USER_ROOT_FIRST};
use super::pagetable::*;
#[allow(unused_imports)]
use core::fmt::Write;

/// The flags of a leaf as `rwxuad`.
pub fn flag_letters(flags: u64) -> [u8; 6] {
    let mut s = *b"------";
    for (i, (bit, c)) in [(PTE_R, b'r'), (PTE_W, b'w'), (PTE_X, b'x'), (PTE_U, b'u'), (PTE_A, b'a'), (PTE_D, b'd')]
        .iter()
        .enumerate()
    {
        if flags & bit != 0 {
            s[i] = *c;
        }
    }
    s
}

/// The page-table page at physical address `pa`.
#[allow(dead_code)]
fn table(pa: usize) -> &'static Table {
    unsafe { &*(pa as *const Table) }
}

pub fn vmprint(pt: &PageTable, out: &mut dyn Write) {
    // BEGIN SOLUTION
    let _ = writeln!(out, "page table {:#x}", pt.root());
    for i in USER_ROOT_FIRST..USER_ROOT_END {
        let e2 = pt.root_entry(i);
        if !e2.is_valid() {
            continue;
        }
        let va2 = i << 30;
        let _ = writeln!(out, " ..[{}] va {:#x} -> table {:#x}", i, va2, e2.pa());
        let t1 = table(e2.pa());
        for (j, e1) in t1.entries.iter().enumerate() {
            if !e1.is_valid() {
                continue;
            }
            let va1 = va2 | (j << 21);
            let _ = writeln!(out, " .. ..[{}] va {:#x} -> table {:#x}", j, va1, e1.pa());
            let t0 = table(e1.pa());
            for (k, e0) in t0.entries.iter().enumerate() {
                if !e0.is_valid() {
                    continue;
                }
                let va0 = va1 | (k << 12);
                let f = flag_letters(e0.flags());
                let _ = writeln!(
                    out,
                    " .. .. ..[{}] va {:#x} -> pa {:#x} {}",
                    k,
                    va0,
                    e0.pa(),
                    core::str::from_utf8(&f).unwrap()
                );
            }
        }
    }
    // END SOLUTION
    // STUDENT: let _ = (pt, out, table as fn(usize) -> &'static Table); // TODO (tier 1)
}

pub fn va2pa(pt: &PageTable, va: usize) -> Option<usize> {
    // BEGIN SOLUTION
    if !super::layout::is_user_addr(va) {
        return None;
    }
    let e2 = pt.root_entry(vpn(2, va));
    if !e2.is_valid() || e2.is_leaf() {
        return None;
    }
    let e1 = table(e2.pa()).entries[vpn(1, va)];
    if !e1.is_valid() || e1.is_leaf() {
        return None;
    }
    let e0 = table(e1.pa()).entries[vpn(0, va)];
    if !e0.is_leaf() || !e0.has(PTE_U) {
        return None;
    }
    Some(e0.pa() + va % PAGE_SIZE)
    // END SOLUTION
    // STUDENT: let _ = (pt, va);
    // STUDENT: None // TODO (tier 1)
}
