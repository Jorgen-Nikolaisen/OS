//! User address spaces.
//!
//! An `AddressSpace` is a process's page table plus bookkeeping about its
//! layout:
//!
//! ```text
//!  USER_BASE  [ code | rodata | data | bss ][ heap -> brk ]  ...  [guard][ stack ] USER_TOP
//! ```
//!
//! The kernel never dereferences user pointers. `copy_in` / `copy_out` walk
//! the page table in software and copy through the kernel's identity map of
//! RAM. That is also where the Lab 2 features hook in:
//!
//! * lazy allocation: heap pages are allocated on first touch (page fault,
//!   or `copy_*` hitting an unmapped heap page) - see `lazy.rs`;
//! * copy-on-write fork: pages are shared read-only after fork and copied
//!   on the first write - see `cow.rs`;
//! * swapping: pages can be evicted to disk and faulted back in - `swap.rs`.

use super::addr::{page_round_down, page_round_up, PAGE_SIZE};
use super::layout::*;
use super::pagetable::*;
use super::{cow, kvm, lazy, pmm, swap};
use abi::Errno;
use alloc::string::String;
use alloc::vec::Vec;

/// Which Lab 2 features are switched on (boot options `vm.lazy`, `vm.cow`,
/// `vm.swap`). Read once at boot.
pub struct VmFeatures {
    pub lazy: bool,
    pub cow: bool,
    pub swap: bool,
    /// Page replacement policy for swapping (`vm.policy=`, default fifo).
    pub policy: &'static str,
}

pub static FEATURES: crate::sync::Once<VmFeatures> = crate::sync::Once::new();

pub fn features() -> &'static VmFeatures {
    &FEATURES
}

pub struct AddressSpace {
    pub pt: PageTable,
    /// First heap address (page aligned, right after the program image).
    pub heap_base: usize,
    /// Current program break: the heap is `[heap_base, brk)`.
    pub brk: usize,
    /// Lowest address of the main thread's stack.
    pub stack_low: usize,
    /// Number of mapped (resident) user pages.
    pub resident: usize,
    /// Number of threads using this address space (for TLB shootdowns).
    pub threads: usize,
    /// Statistics.
    pub faults: u64,
    pub swap_outs: u64,
    pub swap_ins: u64,
    /// Lab 2, tier 4: maximum resident pages (0 = unlimited).
    pub rss_limit: usize,
    /// Lab 2, tier 4: state of the page replacement policy.
    pub swap_state: Option<swap::SwapState>,
}

impl AddressSpace {
    /// An empty address space (kernel half only).
    pub fn new() -> Result<AddressSpace, Errno> {
        Ok(AddressSpace {
            pt: kvm::new_user_pagetable()?,
            heap_base: USER_BASE,
            brk: USER_BASE,
            stack_low: USER_STACK_TOP,
            resident: 0,
            threads: 1,
            faults: 0,
            swap_outs: 0,
            swap_ins: 0,
            rss_limit: 0,
            swap_state: None,
        })
    }

    pub fn satp(&self) -> usize {
        self.pt.satp()
    }

    /// Flush stale translations after changing or removing PTEs: locally,
    /// and on other harts if threads of this process may be running there.
    pub fn flush_tlb(&self) {
        crate::riscv::sfence_vma();
        if self.threads > 1 {
            super::tlb::shootdown(self.satp());
        }
    }

    /// Map one fresh zero-filled page at `va` (no-op if already mapped:
    /// then just add `flags`). Used for loading programs.
    pub fn map_zeroed_page(&mut self, va: usize, flags: u64) -> Result<usize, Errno> {
        let va = page_round_down(va);
        if let Some(pte) = self.pt.walk(va, false) {
            if pte.is_valid() {
                pte.set_flags(flags | PTE_U);
                return Ok(pte.pa());
            }
        }
        // At the RSS limit? Then evict a page first (Lab 2, tier 4).
        swap::make_room(self)?;
        let frame = pmm::alloc_zeroed().ok_or(Errno::ENOMEM)?;
        if let Err(e) = self.pt.map_page(va, frame, flags | PTE_U | PTE_A | PTE_D) {
            pmm::free(frame);
            return Err(e);
        }
        self.resident += 1;
        swap::note_mapped(self, va);
        Ok(frame)
    }

    /// Map zero-filled pages covering `[va, va+len)`.
    pub fn map_zeroed(&mut self, va: usize, len: usize, flags: u64) -> Result<(), Errno> {
        let mut a = page_round_down(va);
        let end = page_round_up(va + len);
        while a < end {
            self.map_zeroed_page(a, flags)?;
            a += PAGE_SIZE;
        }
        Ok(())
    }

    /// Unmap and free the pages covering `[va, va+len)` (missing pages are
    /// skipped). Flushes the TLB.
    pub fn unmap(&mut self, va: usize, len: usize) {
        let mut a = page_round_down(va);
        let end = page_round_up(va + len);
        while a < end {
            if let Some(old) = self.pt.unmap_page(a) {
                if old.is_valid() {
                    pmm::free(old.pa());
                    self.resident -= 1;
                    swap::note_unmapped(self, a);
                } else if old.has(PTE_SWAPPED) {
                    swap::free_slot_of(old);
                }
            }
            a += PAGE_SIZE;
        }
        self.flush_tlb();
    }

    /// Is `va` inside the heap `[heap_base, brk)`?
    pub fn in_heap(&self, va: usize) -> bool {
        va >= self.heap_base && va < self.brk
    }

    /// Grow or shrink the heap by `incr` bytes; returns the old break.
    pub fn sbrk(&mut self, incr: isize) -> Result<usize, Errno> {
        let old = self.brk;
        let new = if incr >= 0 {
            old.checked_add(incr as usize).ok_or(Errno::ENOMEM)?
        } else {
            old.checked_sub(incr.unsigned_abs()).ok_or(Errno::EINVAL)?
        };
        if new < self.heap_base {
            return Err(Errno::EINVAL);
        }
        // keep at least one unmapped guard page below the stack
        if new > self.stack_low - PAGE_SIZE {
            return Err(Errno::ENOMEM);
        }
        if new > old {
            if !features().lazy {
                // Eager: allocate every page right away.
                let mut a = page_round_up(old);
                while a < page_round_up(new) {
                    if let Err(e) = self.map_zeroed_page(a, PTE_R | PTE_W) {
                        self.unmap(page_round_up(old), a - page_round_up(old));
                        return Err(e);
                    }
                    a += PAGE_SIZE;
                }
            }
            // Lazy (Lab 2, tier 2): nothing to do now; pages are allocated
            // by the page-fault handler on first touch.
        } else if new < old {
            let lo = page_round_up(new);
            let hi = page_round_up(old);
            if hi > lo {
                self.unmap(lo, hi - lo);
            }
        }
        self.brk = new;
        Ok(old)
    }

    /// A copy of this address space for a child process (fork).
    pub fn fork_copy(&mut self) -> Result<AddressSpace, Errno> {
        let mut child = AddressSpace::new()?;
        child.heap_base = self.heap_base;
        child.brk = self.brk;
        child.stack_low = self.stack_low;
        child.rss_limit = self.rss_limit;
        // Resident pages: copied, or shared copy-on-write.
        let result = if features().cow {
            cow::share_for_fork(self, &mut child)
        } else {
            copy_all_pages(self, &mut child)
        };
        // Swapped-out pages: shared swap slots (Lab 2, tier 4).
        match result.and_then(|()| swap::fork(self, &mut child)) {
            Ok(()) => Ok(child),
            Err(e) => Err(e), // `child` is dropped and frees what was copied
        }
    }

    /// Physical address backing user address `va`, for reading.
    /// Faults the page in if a Lab 2 feature allows it.
    pub fn page_for_read(&mut self, va: usize) -> Result<usize, Errno> {
        let page = page_round_down(va);
        if !is_user_addr(page) {
            return Err(Errno::EFAULT);
        }
        for _ in 0..2 {
            match self.pt.lookup(page) {
                Some(pte) if pte.is_valid() => {
                    if !pte.has(PTE_U | PTE_R) {
                        return Err(Errno::EFAULT);
                    }
                    if !pte.has(PTE_A) {
                        // The kernel uses the page through its own mapping,
                        // which does not set the user PTE's accessed bit.
                        if let Some(p) = self.pt.walk(page, false) {
                            p.set_flags(PTE_A);
                        }
                    }
                    return Ok(pte.pa());
                }
                Some(pte) if pte.has(PTE_SWAPPED) => {
                    swap::swap_in(self, page)?;
                }
                _ => {
                    if features().lazy && self.in_heap(page) {
                        lazy::alloc_page(self, page)?;
                    } else {
                        return Err(Errno::EFAULT);
                    }
                }
            }
        }
        Err(Errno::EFAULT)
    }

    /// Physical address backing user address `va`, for writing.
    pub fn page_for_write(&mut self, va: usize) -> Result<usize, Errno> {
        let page = page_round_down(va);
        // make sure it is present (lazy / swapped pages come in here)
        self.page_for_read(page)?;
        let pte = self.pt.lookup(page).ok_or(Errno::EFAULT)?;
        if pte.has(PTE_COW) && features().cow {
            cow::break_cow(self, page)?;
            let pte = self.pt.lookup(page).ok_or(Errno::EFAULT)?;
            return Ok(pte.pa());
        }
        if !pte.has(PTE_W) {
            return Err(Errno::EFAULT);
        }
        if let Some(p) = self.pt.walk(page, false) {
            p.set_flags(PTE_D);
        }
        Ok(pte.pa())
    }

    /// Copy `src` to user address `dst`.
    pub fn copy_out(&mut self, dst: usize, src: &[u8]) -> Result<(), Errno> {
        if !is_user_range(dst, src.len()) {
            return Err(Errno::EFAULT);
        }
        let mut done = 0;
        while done < src.len() {
            let va = dst + done;
            let pa = self.page_for_write(va)?;
            let off = va % PAGE_SIZE;
            let n = (PAGE_SIZE - off).min(src.len() - done);
            unsafe {
                core::ptr::copy_nonoverlapping(src[done..].as_ptr(), (pa + off) as *mut u8, n);
            }
            done += n;
        }
        Ok(())
    }

    /// Copy from user address `src` into `dst`.
    pub fn copy_in(&mut self, dst: &mut [u8], src: usize) -> Result<(), Errno> {
        if !is_user_range(src, dst.len()) {
            return Err(Errno::EFAULT);
        }
        let mut done = 0;
        while done < dst.len() {
            let va = src + done;
            let pa = self.page_for_read(va)?;
            let off = va % PAGE_SIZE;
            let n = (PAGE_SIZE - off).min(dst.len() - done);
            unsafe {
                core::ptr::copy_nonoverlapping((pa + off) as *const u8, dst[done..].as_mut_ptr(), n);
            }
            done += n;
        }
        Ok(())
    }

    /// Read a NUL-terminated string of at most `max` bytes from user memory.
    pub fn copy_in_str(&mut self, src: usize, max: usize) -> Result<String, Errno> {
        let mut bytes = Vec::new();
        let mut va = src;
        loop {
            if bytes.len() >= max {
                return Err(Errno::ENAMETOOLONG);
            }
            let pa = self.page_for_read(va)?;
            let off = va % PAGE_SIZE;
            let avail = (PAGE_SIZE - off).min(max - bytes.len());
            let chunk = unsafe { core::slice::from_raw_parts((pa + off) as *const u8, avail) };
            match chunk.iter().position(|&b| b == 0) {
                Some(i) => {
                    bytes.extend_from_slice(&chunk[..i]);
                    break;
                }
                None => {
                    bytes.extend_from_slice(chunk);
                    va += avail;
                }
            }
        }
        String::from_utf8(bytes).map_err(|_| Errno::EINVAL)
    }

    /// Copy a plain-old-data value out to user memory.
    pub fn write_val<T: Copy>(&mut self, dst: usize, v: &T) -> Result<(), Errno> {
        let bytes = unsafe { core::slice::from_raw_parts(v as *const T as *const u8, core::mem::size_of::<T>()) };
        self.copy_out(dst, bytes)
    }

    /// Copy a plain-old-data value in from user memory.
    pub fn read_val<T: Copy>(&mut self, src: usize) -> Result<T, Errno> {
        let mut v = core::mem::MaybeUninit::<T>::uninit();
        let bytes = unsafe { core::slice::from_raw_parts_mut(v.as_mut_ptr() as *mut u8, core::mem::size_of::<T>()) };
        self.copy_in(bytes, src)?;
        Ok(unsafe { v.assume_init() })
    }

    /// Handle a page fault at `va` caused by an access of `kind`.
    pub fn handle_fault(&mut self, va: usize, kind: FaultKind) -> Result<(), Errno> {
        self.faults += 1;
        let page = page_round_down(va);
        if !is_user_addr(page) {
            return Err(Errno::EFAULT);
        }
        if let Some(pte) = self.pt.walk(page, false) {
            if pte.is_valid() && pte.has(PTE_U) {
                let allowed = match kind {
                    FaultKind::Read => pte.has(PTE_R),
                    FaultKind::Write => pte.has(PTE_W),
                    FaultKind::Exec => pte.has(PTE_X),
                };
                if allowed && !(pte.has(PTE_A) && (kind != FaultKind::Write || pte.has(PTE_D))) {
                    // Hardware without automatic A/D updates: set them ourselves.
                    pte.set_flags(PTE_A | if kind == FaultKind::Write { PTE_D } else { 0 });
                    crate::riscv::sfence_vma();
                    return Ok(());
                }
                if allowed {
                    // Spurious fault (stale TLB entry after another hart
                    // changed this PTE): flushing is enough.
                    crate::riscv::sfence_vma();
                    return Ok(());
                }
                if kind == FaultKind::Write && pte.has(PTE_COW) && features().cow {
                    return cow::break_cow(self, page);
                }
                return Err(Errno::EFAULT);
            }
            if pte.has(PTE_SWAPPED) {
                return swap::swap_in(self, page);
            }
        }
        if features().lazy && self.in_heap(page) && kind != FaultKind::Exec {
            return lazy::alloc_page(self, page);
        }
        Err(Errno::EFAULT)
    }

    /// Physical address for `va` (no faulting in), for `va2pa`.
    #[allow(dead_code)]
    pub fn translate(&self, va: usize) -> Option<usize> {
        let pte = self.pt.lookup(page_round_down(va))?;
        if pte.is_valid() && pte.has(PTE_U) {
            Some(pte.pa() + va % PAGE_SIZE)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FaultKind {
    Read,
    Write,
    Exec,
}

/// Eager fork: give the child its own copy of every page.
fn copy_all_pages(parent: &mut AddressSpace, child: &mut AddressSpace) -> Result<(), Errno> {
    let mut err = None;
    let mut pages = Vec::new();
    parent.pt.for_each_leaf(USER_ROOT_FIRST, USER_ROOT_END, |va, pte| {
        if pte.is_valid() {
            pages.push((va, *pte));
        }
    });
    for (va, pte) in pages {
        let frame = match pmm::alloc() {
            Some(f) => f,
            None => {
                err = Some(Errno::ENOMEM);
                break;
            }
        };
        unsafe { core::ptr::copy_nonoverlapping(pte.pa() as *const u8, frame as *mut u8, PAGE_SIZE) };
        if let Err(e) = child.pt.map_page(va, frame, pte.flags() & !PTE_V) {
            pmm::free(frame);
            err = Some(e);
            break;
        }
        child.resident += 1;
    }
    match err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

impl Drop for AddressSpace {
    fn drop(&mut self) {
        // Free every user frame (shared COW frames just lose a reference),
        // swap slots, page-table pages, then the root.
        let mut frames = Vec::new();
        self.pt.for_each_leaf(USER_ROOT_FIRST, USER_ROOT_END, |_va, pte| {
            if pte.is_valid() {
                frames.push(pte.pa());
            } else if pte.has(PTE_SWAPPED) {
                swap::free_slot_of(*pte);
            }
            *pte = Pte::empty();
        });
        for f in frames {
            pmm::free(f);
        }
        self.pt.free_tables(USER_ROOT_FIRST, USER_ROOT_END);
        self.pt.free_root();
    }
}

/// Page fault from user mode (called by `user_trap`).
pub fn handle_page_fault(stval: usize, scause: usize) -> Result<(), Errno> {
    let kind = match scause {
        crate::trap::EXC_INST_PAGE_FAULT => FaultKind::Exec,
        crate::trap::EXC_LOAD_PAGE_FAULT => FaultKind::Read,
        _ => FaultKind::Write,
    };
    let p = crate::task::current_process();
    let mut mm = p.mm.lock();
    mm.handle_fault(stval, kind)
}
