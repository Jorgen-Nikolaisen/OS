//! TLB shootdowns.
//!
//! Each hart caches translations in its TLB. When we change or remove a PTE
//! of an address space that is *also loaded on other harts* (threads of the
//! same process running in parallel), those harts must flush too, or they
//! keep using the old mapping - possibly to a frame that has been freed.
//!
//! We flag the harts that currently have the page table loaded, send them an
//! IPI and wait until each one has flushed. (Harts flush anyway whenever they
//! switch page tables, so only those running this address space matter.)

use crate::cpu::{cpu, cpuid, pop_off, push_off, MAX_CPUS};
use core::sync::atomic::Ordering;

pub fn shootdown(satp: usize) {
    assert!(crate::cpu::mycpu().noff() == 0, "tlb::shootdown with a spinlock held would deadlock");
    push_off();
    let me = cpuid();
    let mut mask = 0usize;
    for h in 0..MAX_CPUS {
        let c = cpu(h);
        if h == me || !c.online.load(Ordering::Acquire) {
            continue;
        }
        if unsafe { *c.satp.get() } == satp {
            c.tlb_flush.store(true, Ordering::Release);
            mask |= 1 << h;
        }
    }
    crate::riscv::sfence_vma();
    if mask != 0 {
        crate::sbi::send_ipi(mask);
    }
    pop_off();
    assert!(crate::riscv::intr_get(), "tlb::shootdown needs interrupts enabled");
    // Wait (interrupts on, so we can serve other harts' shootdowns meanwhile).
    for h in 0..MAX_CPUS {
        if mask & (1 << h) != 0 {
            while cpu(h).tlb_flush.load(Ordering::Acquire) {
                core::hint::spin_loop();
            }
        }
    }
}

/// Called from the IPI handler after flushing (nothing to do: the flag is
/// the acknowledgement).
pub fn ack() {}
