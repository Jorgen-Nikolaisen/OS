//! The kernel's address space: built once at boot, then shared by every
//! process page table (root entries 0..4 are copied into each new table).

use super::layout::*;
use super::pagetable::*;
use super::pmm;
use crate::sync::Once;

static KERNEL_PT: Once<PageTable> = Once::new();

/// Build the kernel page table: MMIO and RAM as identity-mapped gigapages,
/// plus a kernel stack (with guard page) for every task slot.
pub fn init() {
    let mut pt = PageTable::new().expect("kvm: no memory for the root table");

    // Devices: UART, virtio, PLIC, CLINT, test finisher all live below 1 GiB.
    pt.map_gigapage(0, 0, PTE_R | PTE_W | PTE_A | PTE_D | PTE_G);
    // RAM (kernel image, heap, every physical frame).
    pt.map_gigapage(KERNBASE, KERNBASE, PTE_R | PTE_W | PTE_X | PTE_A | PTE_D | PTE_G);

    // Kernel stacks. Mapped once for all slots and never changed, so no TLB
    // shootdowns are ever needed for this region.
    for slot in 0..crate::task::NTASK {
        let bottom = kstack_bottom(slot);
        for p in 0..KSTACK_PAGES {
            let frame = pmm::alloc_zeroed().expect("kvm: no memory for kernel stacks");
            pt.map_page(bottom + p * PAGE_SIZE, frame, PTE_R | PTE_W | PTE_A | PTE_D | PTE_G)
                .expect("kvm: kernel stack mapping failed");
        }
    }
    KERNEL_PT.set(pt);
}

pub fn kernel_pagetable() -> PageTable {
    *KERNEL_PT
}

pub fn kernel_satp() -> usize {
    KERNEL_PT.satp()
}

/// Turn on paging on this hart using the kernel page table.
pub fn init_hart() {
    let satp = kernel_satp();
    crate::riscv::sfence_vma();
    crate::riscv::w_satp(satp);
    crate::riscv::sfence_vma();
    unsafe { *crate::cpu::mycpu().satp.get() = satp };
}

/// Switch this hart to the kernel page table (if it is not already active).
/// Must be called before the last reference to a user page table goes away.
pub fn switch_to_kernel() {
    crate::cpu::push_off();
    let c = crate::cpu::mycpu();
    let satp = kernel_satp();
    unsafe {
        if *c.satp.get() != satp {
            crate::riscv::w_satp(satp);
            crate::riscv::sfence_vma();
            *c.satp.get() = satp;
        }
    }
    crate::cpu::pop_off();
}

/// A fresh page table for a user process: empty user half, shared kernel half.
pub fn new_user_pagetable() -> Result<PageTable, abi::Errno> {
    let mut pt = PageTable::new()?;
    let k = *KERNEL_PT;
    for i in 0..USER_ROOT_FIRST {
        pt.set_root_entry(i, k.root_entry(i));
    }
    Ok(pt)
}
