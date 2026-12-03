//! Thin wrappers around RISC-V instructions and CSRs used by the kernel.
#![allow(dead_code)] // a toolbox: not every helper is used (yet)

use core::arch::asm;

// sstatus bits
pub const SSTATUS_SIE: usize = 1 << 1; // supervisor interrupt enable
pub const SSTATUS_SPIE: usize = 1 << 5; // previous SIE (restored by sret)
pub const SSTATUS_SPP: usize = 1 << 8; // previous privilege (1 = S, 0 = U)
pub const SSTATUS_SUM: usize = 1 << 18; // permit supervisor access to user pages
/// Floating-point unit state: Off / Initial / Clean / Dirty.
pub const SSTATUS_FS_MASK: usize = 3 << 13;
pub const SSTATUS_FS_INITIAL: usize = 1 << 13;
pub const SSTATUS_FS_CLEAN: usize = 2 << 13;
pub const SSTATUS_FS_DIRTY: usize = 3 << 13;

// sie / sip bits
pub const SIE_SSIE: usize = 1 << 1; // software (IPI)
pub const SIE_STIE: usize = 1 << 5; // timer
pub const SIE_SEIE: usize = 1 << 9; // external (PLIC)

macro_rules! csr_read {
    ($name:ident, $csr:literal) => {
        #[inline(always)]
        pub fn $name() -> usize {
            let v: usize;
            unsafe { asm!(concat!("csrr {}, ", $csr), out(reg) v) };
            v
        }
    };
}
macro_rules! csr_write {
    ($name:ident, $csr:literal) => {
        #[inline(always)]
        pub fn $name(v: usize) {
            unsafe { asm!(concat!("csrw ", $csr, ", {}"), in(reg) v) };
        }
    };
}

csr_read!(r_sstatus, "sstatus");
csr_write!(w_sstatus, "sstatus");
csr_read!(r_sip, "sip");
csr_write!(w_sip, "sip");
csr_read!(r_sie, "sie");
csr_write!(w_sie, "sie");
csr_read!(r_sepc, "sepc");
csr_write!(w_sepc, "sepc");
csr_read!(r_scause, "scause");
csr_read!(r_stval, "stval");
csr_write!(w_stvec, "stvec");
csr_read!(r_satp, "satp");
csr_write!(w_sscratch, "sscratch");
csr_read!(r_time, "time");

#[inline(always)]
pub fn w_satp(v: usize) {
    unsafe { asm!("csrw satp, {}", in(reg) v) };
}

/// Flush the whole TLB of this hart.
#[inline(always)]
pub fn sfence_vma() {
    unsafe { asm!("sfence.vma zero, zero") };
}

#[inline(always)]
pub fn intr_on() {
    unsafe { asm!("csrs sstatus, {}", in(reg) SSTATUS_SIE) };
}

#[inline(always)]
pub fn intr_off() {
    unsafe { asm!("csrc sstatus, {}", in(reg) SSTATUS_SIE) };
}

#[inline(always)]
pub fn intr_get() -> bool {
    r_sstatus() & SSTATUS_SIE != 0
}

/// The hart id. The kernel keeps it in `tp` (set at boot and on every trap).
/// Only meaningful while interrupts are off: with interrupts on, the current
/// thread may be moved to another CPU at any moment.
#[inline(always)]
pub fn r_tp() -> usize {
    let v: usize;
    unsafe { asm!("mv {}, tp", out(reg) v) };
    v
}

#[inline(always)]
pub fn r_fp() -> usize {
    let v: usize;
    unsafe { asm!("mv {}, s0", out(reg) v) };
    v
}

#[inline(always)]
pub fn wfi() {
    unsafe { asm!("wfi") };
}

/// Make the hart's view of memory consistent (used around MMIO / DMA).
#[inline(always)]
pub fn fence() {
    unsafe { asm!("fence rw, rw") };
}
