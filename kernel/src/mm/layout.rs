//! The virtual memory map. Every address space (kernel and each process)
//! shares the kernel half; user space is private.
//!
//! ```text
//!  virtual address              root PTE   contents
//!  0x00_0000_0000..0x00_4000_0000  [0]   MMIO devices, identity (1 GiB page)
//!  0x00_4000_0000..0x00_8000_0000  [1]   kernel stacks (4 KiB pages + guards)
//!  0x00_8000_0000..0x00_C000_0000  [2]   RAM, identity (1 GiB page)
//!  0x00_C000_0000..0x01_0000_0000  [3]   (unused)
//!  0x01_0000_0000..0x40_0000_0000  [4..256) user space: code, heap, stack
//! ```
//!
//! Kernel mappings have no `U` bit, so user code cannot touch them. Since the
//! kernel half is identical everywhere, a trap from user mode does not need to
//! switch page tables (unlike xv6), but the kernel still never dereferences
//! user pointers directly: it uses `copy_in`/`copy_out`, which walk the
//! process's page table in software.

pub use super::addr::PAGE_SIZE;

/// Start of RAM on QEMU `virt`; the kernel image is loaded here.
pub const KERNBASE: usize = 0x8000_0000;

/// Kernel stacks live in their own region with an unmapped guard page below
/// each, so a kernel stack overflow faults instead of corrupting memory.
pub const KSTACK_BASE: usize = 0x4000_0000;
pub const KSTACK_PAGES: usize = 16; // 64 KiB per thread
pub const KSTACK_SIZE: usize = KSTACK_PAGES * PAGE_SIZE;
const KSTACK_STRIDE: usize = (KSTACK_PAGES + 1) * PAGE_SIZE;

/// Lowest stack address of task slot `slot` (just above its guard page).
pub const fn kstack_bottom(slot: usize) -> usize {
    KSTACK_BASE + slot * KSTACK_STRIDE + PAGE_SIZE
}

/// Initial stack pointer (one past the highest address) for task slot `slot`.
pub const fn kstack_top(slot: usize) -> usize {
    kstack_bottom(slot) + KSTACK_SIZE
}

pub fn is_kstack_addr(a: usize) -> bool {
    if a < KSTACK_BASE || a >= KSTACK_BASE + crate::task::NTASK * KSTACK_STRIDE {
        return false;
    }
    (a - KSTACK_BASE) % KSTACK_STRIDE >= PAGE_SIZE
}

/// If `a` lies in a kernel stack guard page, the slot it belongs to.
pub fn kstack_guard_slot(a: usize) -> Option<usize> {
    if a < KSTACK_BASE || a >= KSTACK_BASE + crate::task::NTASK * KSTACK_STRIDE {
        return None;
    }
    let off = a - KSTACK_BASE;
    if off % KSTACK_STRIDE < PAGE_SIZE {
        Some(off / KSTACK_STRIDE)
    } else {
        None
    }
}

/// User programs are linked at this address (see user/linker.ld).
pub const USER_BASE: usize = 0x1_0000_0000;
/// One past the highest user address (end of the lower half of Sv39).
pub const USER_TOP: usize = 0x40_0000_0000;
/// The main thread's stack ends here (one unmapped page below USER_TOP).
pub const USER_STACK_TOP: usize = USER_TOP - PAGE_SIZE;
pub const USER_STACK_PAGES: usize = 16; // 64 KiB
/// Root page-table entries that belong to user space.
pub const USER_ROOT_FIRST: usize = 4;
pub const USER_ROOT_END: usize = 256;

pub fn is_user_addr(va: usize) -> bool {
    (USER_BASE..USER_TOP).contains(&va)
}

/// Check that `[va, va+len)` lies entirely inside user space.
pub fn is_user_range(va: usize, len: usize) -> bool {
    match va.checked_add(len) {
        Some(end) => va >= USER_BASE && end <= USER_TOP,
        None => false,
    }
}
