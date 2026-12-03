//! Sv39 page tables.
//!
//! A virtual address is split into three 9-bit indices (VPN[2], VPN[1],
//! VPN[0]) and a 12-bit offset. Each level is a 4 KiB table of 512 entries.
//! A valid entry with any of R/W/X set is a *leaf* (it maps memory); one with
//! none of them points to the next-level table. Leaves at the top level map
//! 1 GiB "gigapages" - the kernel uses those for RAM and MMIO.
//!
//! Because the kernel identity-maps all RAM, a page table's physical address
//! can be used directly as a pointer.
#![allow(dead_code)] // (helpers for the labs; the student stubs do not use them all)

use super::addr::{align_down, vpn, PAGE_SIZE, PTE_PER_TABLE};
use super::pmm;
use abi::Errno;

// Sv39 PTE flags
pub const PTE_V: u64 = 1 << 0; // Valid
pub const PTE_R: u64 = 1 << 1; // Read
pub const PTE_W: u64 = 1 << 2; // Write
pub const PTE_X: u64 = 1 << 3; // Execute
pub const PTE_U: u64 = 1 << 4; // User
pub const PTE_G: u64 = 1 << 5; // Global
pub const PTE_A: u64 = 1 << 6; // Accessed
pub const PTE_D: u64 = 1 << 7; // Dirty
/// Software bit (RSW 0): page is copy-on-write (Lab 2, tier 3).
pub const PTE_COW: u64 = 1 << 8;
/// Software bit (RSW 1): with V clear, the page is swapped out and the PPN
/// field holds the swap slot (Lab 2, tier 4).
pub const PTE_SWAPPED: u64 = 1 << 9;

pub const PTE_FLAGS_MASK: u64 = 0x3ff;

#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Pte(pub u64);

impl Pte {
    pub const fn new(pa: usize, flags: u64) -> Self {
        Pte((((pa >> 12) as u64) << 10) | (flags & PTE_FLAGS_MASK))
    }
    pub const fn empty() -> Self {
        Pte(0)
    }
    pub const fn ppn(self) -> u64 {
        self.0 >> 10
    }
    /// Physical address this entry points to.
    pub const fn pa(self) -> usize {
        (self.ppn() << 12) as usize
    }
    pub const fn flags(self) -> u64 {
        self.0 & PTE_FLAGS_MASK
    }
    pub const fn is_valid(self) -> bool {
        self.0 & PTE_V != 0
    }
    /// A valid leaf (maps memory, as opposed to pointing to a table).
    pub const fn is_leaf(self) -> bool {
        self.is_valid() && self.0 & (PTE_R | PTE_W | PTE_X) != 0
    }
    pub const fn has(self, f: u64) -> bool {
        self.0 & f == f
    }
    pub fn set_flags(&mut self, f: u64) {
        self.0 |= f & PTE_FLAGS_MASK;
    }
    pub fn clear_flags(&mut self, f: u64) {
        self.0 &= !(f & PTE_FLAGS_MASK);
    }
}

impl core::fmt::Debug for Pte {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "Pte(pa={:#x}, flags={})", self.pa(), flag_string(self.flags()))
    }
}

/// e.g. "VRWXUGAD" with '-' for clear bits (C = COW, S = swapped).
pub fn flag_string(flags: u64) -> heapless_str::Str<10> {
    let names = [
        (PTE_V, 'V'), (PTE_R, 'R'), (PTE_W, 'W'), (PTE_X, 'X'), (PTE_U, 'U'),
        (PTE_G, 'G'), (PTE_A, 'A'), (PTE_D, 'D'), (PTE_COW, 'C'), (PTE_SWAPPED, 'S'),
    ];
    let mut s = heapless_str::Str::<10>::new();
    for (bit, c) in names {
        s.push(if flags & bit != 0 { c } else { '-' });
    }
    s
}

/// A tiny fixed-capacity string, so flag_string works without the heap.
pub mod heapless_str {
    pub struct Str<const N: usize> {
        buf: [u8; N],
        len: usize,
    }
    impl<const N: usize> Str<N> {
        pub const fn new() -> Self {
            Str { buf: [0; N], len: 0 }
        }
        pub fn push(&mut self, c: char) {
            if self.len < N {
                self.buf[self.len] = c as u8;
                self.len += 1;
            }
        }
        pub fn as_str(&self) -> &str {
            core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
        }
    }
    impl<const N: usize> core::fmt::Display for Str<N> {
        fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
            f.write_str(self.as_str())
        }
    }
}

#[repr(C, align(4096))]
pub struct Table {
    pub entries: [Pte; PTE_PER_TABLE],
}

/// A handle to a page table tree (just the physical address of its root).
/// It does not free anything on drop; owners call `destroy`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PageTable {
    root: usize,
}

#[inline]
fn table_at(pa: usize) -> *mut Table {
    pa as *mut Table
}

impl PageTable {
    /// Allocate an empty page table.
    pub fn new() -> Result<PageTable, Errno> {
        let root = pmm::alloc_zeroed().ok_or(Errno::ENOMEM)?;
        Ok(PageTable { root })
    }

    #[allow(dead_code)]
    pub const fn from_root(root: usize) -> PageTable {
        PageTable { root }
    }

    pub fn root(&self) -> usize {
        self.root
    }

    /// The value to load into `satp` to use this table (Sv39 mode).
    pub fn satp(&self) -> usize {
        (8usize << 60) | (self.root >> 12)
    }

    /// Direct access to a root entry (used to share the kernel half).
    pub fn root_entry(&self, idx: usize) -> Pte {
        unsafe { (*table_at(self.root)).entries[idx] }
    }

    pub fn set_root_entry(&mut self, idx: usize, pte: Pte) {
        unsafe { (*table_at(self.root)).entries[idx] = pte }
    }

    /// Find the leaf-level (level 0) PTE for `va`. With `alloc`, missing
    /// intermediate tables are created. Returns `None` if a table is missing
    /// (and `alloc` is false), allocation fails, or `va` is covered by a
    /// gigapage/megapage.
    pub fn walk(&self, va: usize, alloc: bool) -> Option<&'static mut Pte> {
        let mut table = table_at(self.root);
        for level in [2, 1] {
            let pte = unsafe { &mut (*table).entries[vpn(level, va)] };
            if pte.is_valid() {
                if pte.is_leaf() {
                    return None; // superpage: no level-0 entry exists
                }
            } else {
                if !alloc {
                    return None;
                }
                let new = pmm::alloc_zeroed()?;
                *pte = Pte::new(new, PTE_V);
            }
            table = table_at(pte.pa());
        }
        Some(unsafe { &mut (*table).entries[vpn(0, va)] })
    }

    /// The PTE (by value) mapping `va`, if there is a level-0 entry.
    pub fn lookup(&self, va: usize) -> Option<Pte> {
        self.walk(va, false).map(|p| *p)
    }

    /// Map the 4 KiB page at `va` to frame `pa`. Fails with EEXIST if `va`
    /// is already mapped.
    pub fn map_page(&mut self, va: usize, pa: usize, flags: u64) -> Result<(), Errno> {
        assert!(va % PAGE_SIZE == 0 && pa % PAGE_SIZE == 0, "map_page: unaligned");
        let pte = self.walk(va, true).ok_or(Errno::ENOMEM)?;
        if pte.is_valid() {
            return Err(Errno::EEXIST);
        }
        *pte = Pte::new(pa, flags | PTE_V);
        Ok(())
    }

    /// Map `[va, va+size)` to `[pa, pa+size)` with 4 KiB pages.
    #[allow(dead_code)]
    pub fn map_range(&mut self, va: usize, pa: usize, size: usize, flags: u64) -> Result<(), Errno> {
        let mut a = align_down(va, PAGE_SIZE);
        let mut p = align_down(pa, PAGE_SIZE);
        let end = va + size;
        while a < end {
            self.map_page(a, p, flags)?;
            a += PAGE_SIZE;
            p += PAGE_SIZE;
        }
        Ok(())
    }

    /// Map a 1 GiB page with a root-level leaf entry.
    pub fn map_gigapage(&mut self, va: usize, pa: usize, flags: u64) {
        assert!(va % (1 << 30) == 0 && pa % (1 << 30) == 0, "gigapage must be 1 GiB aligned");
        self.set_root_entry(vpn(2, va), Pte::new(pa, flags | PTE_V));
    }

    /// Remove the mapping of the page at `va`; returns the old PTE if it was
    /// valid. Does not free the frame.
    pub fn unmap_page(&mut self, va: usize) -> Option<Pte> {
        let pte = self.walk(va, false)?;
        let old = *pte;
        if !old.is_valid() && old.0 == 0 {
            return None;
        }
        *pte = Pte::empty();
        Some(old)
    }

    /// Translate `va` to a physical address (handles superpages).
    /// Returns (physical address, PTE flags).
    pub fn translate(&self, va: usize) -> Option<(usize, u64)> {
        let mut table = table_at(self.root);
        for level in [2usize, 1, 0] {
            let pte = unsafe { (*table).entries[vpn(level, va)] };
            if !pte.is_valid() {
                return None;
            }
            if pte.is_leaf() {
                let page_size = PAGE_SIZE << (9 * level);
                let off = va & (page_size - 1);
                return Some((pte.pa() + off, pte.flags()));
            }
            table = table_at(pte.pa());
        }
        None
    }

    /// Visit every level-0 PTE that is non-zero in root entries
    /// `[root_lo, root_hi)`, calling `f(va, &mut pte)`.
    pub fn for_each_leaf(&self, root_lo: usize, root_hi: usize, mut f: impl FnMut(usize, &mut Pte)) {
        let root = table_at(self.root);
        for i in root_lo..root_hi {
            let e2 = unsafe { (*root).entries[i] };
            if !e2.is_valid() || e2.is_leaf() {
                continue;
            }
            let t1 = table_at(e2.pa());
            for j in 0..PTE_PER_TABLE {
                let e1 = unsafe { (*t1).entries[j] };
                if !e1.is_valid() || e1.is_leaf() {
                    continue;
                }
                let t0 = table_at(e1.pa());
                for k in 0..PTE_PER_TABLE {
                    let pte = unsafe { &mut (*t0).entries[k] };
                    if pte.0 != 0 {
                        let va = (i << 30) | (j << 21) | (k << 12);
                        f(va, pte);
                    }
                }
            }
        }
    }

    /// Free all page-table pages below root entries `[root_lo, root_hi)`
    /// and clear those entries. Leaf frames are *not* freed (do that first).
    pub fn free_tables(&mut self, root_lo: usize, root_hi: usize) {
        let root = table_at(self.root);
        for i in root_lo..root_hi {
            let e2 = unsafe { (*root).entries[i] };
            if !e2.is_valid() || e2.is_leaf() {
                continue;
            }
            let t1 = table_at(e2.pa());
            for j in 0..PTE_PER_TABLE {
                let e1 = unsafe { (*t1).entries[j] };
                if e1.is_valid() && !e1.is_leaf() {
                    pmm::free(e1.pa());
                }
            }
            pmm::free(e2.pa());
            unsafe { (*root).entries[i] = Pte::empty() };
        }
    }

    /// Free the root table itself. The handle must not be used afterwards.
    pub fn free_root(self) {
        pmm::free(self.root);
    }
}
