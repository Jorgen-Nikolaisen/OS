//! Per-CPU (per-hart) state.
//!
//! Each hart only ever touches its own `Cpu` entry, and only with interrupts
//! disabled (otherwise the thread could migrate to another hart half-way).
//! That is why plain `UnsafeCell`s are fine here.

use crate::riscv::{intr_get, intr_off, intr_on, r_tp};
use crate::task::context::Context;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub use crate::boot::MAX_HARTS as MAX_CPUS;

/// Sentinel for "no task".
pub const NO_TASK: usize = usize::MAX;

#[repr(C, align(64))]
pub struct Cpu {
    /// Depth of push_off() nesting.
    noff: UnsafeCell<i32>,
    /// Were interrupts enabled before the outermost push_off()?
    intena: UnsafeCell<bool>,
    /// Slot index of the task running on this CPU, or NO_TASK.
    current: UnsafeCell<usize>,
    /// The scheduler loop's saved context (we switch to it to pick a task).
    pub sched_ctx: UnsafeCell<Context>,
    /// satp value currently loaded on this hart.
    pub satp: UnsafeCell<usize>,
    /// This hart has finished booting and is scheduling.
    pub online: AtomicBool,
    /// The scheduler loop on this hart is waiting for work (in `wfi`).
    pub idle: AtomicBool,
    /// Another hart asked us to flush our TLB (shootdown).
    pub tlb_flush: AtomicBool,
    /// Timer ticks seen by this hart.
    pub ticks: AtomicU64,
    /// Microseconds spent idle (for `top`-style statistics).
    pub idle_us: AtomicU64,
}

unsafe impl Sync for Cpu {}

impl Cpu {
    const fn new() -> Cpu {
        Cpu {
            noff: UnsafeCell::new(0),
            intena: UnsafeCell::new(false),
            current: UnsafeCell::new(NO_TASK),
            sched_ctx: UnsafeCell::new(Context::zero()),
            satp: UnsafeCell::new(0),
            online: AtomicBool::new(false),
            idle: AtomicBool::new(false),
            tlb_flush: AtomicBool::new(false),
            ticks: AtomicU64::new(0),
            idle_us: AtomicU64::new(0),
        }
    }

    /// Task slot running on this CPU (NO_TASK if the scheduler loop runs).
    pub fn current(&self) -> usize {
        unsafe { *self.current.get() }
    }

    pub fn set_current(&self, t: usize) {
        unsafe { *self.current.get() = t }
    }

    pub fn intena(&self) -> bool {
        unsafe { *self.intena.get() }
    }

    pub fn set_intena(&self, v: bool) {
        unsafe { *self.intena.get() = v }
    }

    pub fn noff(&self) -> i32 {
        unsafe { *self.noff.get() }
    }
}

static CPUS: [Cpu; MAX_CPUS] = [const { Cpu::new() }; MAX_CPUS];

/// Id of the hart we are running on. Call with interrupts disabled.
#[inline(always)]
pub fn cpuid() -> usize {
    r_tp()
}

/// This hart's `Cpu`. Call with interrupts disabled.
#[inline(always)]
pub fn mycpu() -> &'static Cpu {
    &CPUS[cpuid()]
}

pub fn cpu(id: usize) -> &'static Cpu {
    &CPUS[id]
}

/// Number of harts that are online.
#[allow(dead_code)]
pub fn ncpus_online() -> usize {
    CPUS.iter().filter(|c| c.online.load(Ordering::Acquire)).count()
}

/// Like `intr_off()` but nestable: interrupts come back on only after the
/// matching number of `pop_off()` calls, and only if they were on before.
/// Spinlocks use this, so holding two locks and releasing one does not
/// re-enable interrupts.
pub fn push_off() {
    let old = intr_get();
    intr_off();
    let c = mycpu();
    unsafe {
        if *c.noff.get() == 0 {
            *c.intena.get() = old;
        }
        *c.noff.get() += 1;
    }
}

pub fn pop_off() {
    let c = mycpu();
    if intr_get() {
        panic!("pop_off: interrupts are enabled");
    }
    unsafe {
        if *c.noff.get() < 1 {
            panic!("pop_off: unbalanced (noff = {})", *c.noff.get());
        }
        *c.noff.get() -= 1;
        if *c.noff.get() == 0 && *c.intena.get() {
            intr_on();
        }
    }
}
