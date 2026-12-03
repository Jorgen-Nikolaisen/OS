//! Traps: system calls, exceptions and interrupts.
//!
//! There are two trap vectors (like xv6):
//!
//! * `user_vec` - traps from user mode. `sscratch` holds a pointer to the
//!   current thread's [`TrapFrame`]; the vector saves all user registers
//!   there, switches to the thread's kernel stack and calls [`user_trap`].
//!   Returning to user mode goes through [`user_trap_return`] -> `user_ret`.
//! * `kernel_vec` - traps taken while already in the kernel. Interrupts are
//!   handled on the current kernel stack. Exceptions are kernel bugs; they
//!   are handled on a small per-hart emergency stack (the faulting stack may
//!   itself be the problem, e.g. a stack overflow) and end in a panic.
//!
//! Both kinds share one address space layout, so no page-table switch is
//! needed on entry; the process page table is (re)loaded just before
//! returning to user mode.

use crate::cpu::{cpuid, mycpu, MAX_CPUS};
use crate::riscv::*;
use crate::{log_warn, println};
use core::arch::global_asm;
use core::sync::atomic::Ordering;

/// Saved user state of a thread, plus what `user_vec` needs to enter the
/// kernel. Lives at the top of the thread's kernel stack.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TrapFrame {
    /// x0..x31 (`regs[0]` is unused). a0 = regs[10], a7 = regs[17].
    pub regs: [usize; 32],
    /// User program counter.
    pub sepc: usize,
    /// Kernel stack pointer to use on the next trap.
    pub kernel_sp: usize,
    /// Hart id (loaded into `tp`) for the next trap.
    pub kernel_tp: usize,
    /// Emergency stack of that hart (loaded into `sscratch`).
    pub kernel_sscratch: usize,
    /// Floating-point registers f0..f31 and fcsr (saved in `user_trap`
    /// if the program used the FPU, restored on every return to user).
    pub fp: [u64; 32],
    pub fcsr: u64,
}

impl TrapFrame {
    pub const fn zero() -> TrapFrame {
        TrapFrame { regs: [0; 32], sepc: 0, kernel_sp: 0, kernel_tp: 0, kernel_sscratch: 0, fp: [0; 32], fcsr: 0 }
    }
    /// Argument register a`i` (helpers for system calls you add).
    #[allow(dead_code)]
    pub fn a(&self, i: usize) -> usize {
        self.regs[10 + i]
    }
    #[allow(dead_code)]
    pub fn set_sp(&mut self, sp: usize) {
        self.regs[2] = sp;
    }
}

/// Save the FPU registers into `tf` (if the user program changed them).
fn save_fp(tf: &mut TrapFrame) {
    if r_sstatus() & SSTATUS_FS_MASK != SSTATUS_FS_DIRTY {
        return;
    }
    unsafe {
        core::arch::asm!(
            "fsd f0, 0({0})", "fsd f1, 8({0})", "fsd f2, 16({0})", "fsd f3, 24({0})",
            "fsd f4, 32({0})", "fsd f5, 40({0})", "fsd f6, 48({0})", "fsd f7, 56({0})",
            "fsd f8, 64({0})", "fsd f9, 72({0})", "fsd f10, 80({0})", "fsd f11, 88({0})",
            "fsd f12, 96({0})", "fsd f13, 104({0})", "fsd f14, 112({0})", "fsd f15, 120({0})",
            "fsd f16, 128({0})", "fsd f17, 136({0})", "fsd f18, 144({0})", "fsd f19, 152({0})",
            "fsd f20, 160({0})", "fsd f21, 168({0})", "fsd f22, 176({0})", "fsd f23, 184({0})",
            "fsd f24, 192({0})", "fsd f25, 200({0})", "fsd f26, 208({0})", "fsd f27, 216({0})",
            "fsd f28, 224({0})", "fsd f29, 232({0})", "fsd f30, 240({0})", "fsd f31, 248({0})",
            "frcsr {1}",
            in(reg) tf.fp.as_mut_ptr(),
            out(reg) tf.fcsr,
        );
    }
    w_sstatus((r_sstatus() & !SSTATUS_FS_MASK) | SSTATUS_FS_CLEAN);
}

/// Load the thread's FPU registers (it may have been preempted by another
/// thread that used the FPU on this hart).
fn restore_fp(tf: &TrapFrame) {
    w_sstatus((r_sstatus() & !SSTATUS_FS_MASK) | SSTATUS_FS_CLEAN);
    unsafe {
        core::arch::asm!(
            "fld f0, 0({0})", "fld f1, 8({0})", "fld f2, 16({0})", "fld f3, 24({0})",
            "fld f4, 32({0})", "fld f5, 40({0})", "fld f6, 48({0})", "fld f7, 56({0})",
            "fld f8, 64({0})", "fld f9, 72({0})", "fld f10, 80({0})", "fld f11, 88({0})",
            "fld f12, 96({0})", "fld f13, 104({0})", "fld f14, 112({0})", "fld f15, 120({0})",
            "fld f16, 128({0})", "fld f17, 136({0})", "fld f18, 144({0})", "fld f19, 152({0})",
            "fld f20, 160({0})", "fld f21, 168({0})", "fld f22, 176({0})", "fld f23, 184({0})",
            "fld f24, 192({0})", "fld f25, 200({0})", "fld f26, 208({0})", "fld f27, 216({0})",
            "fld f28, 224({0})", "fld f29, 232({0})", "fld f30, 240({0})", "fld f31, 248({0})",
            "fscsr {1}",
            in(reg) tf.fp.as_ptr(),
            in(reg) tf.fcsr,
        );
    }
    // the registers now match the saved copy
    w_sstatus((r_sstatus() & !SSTATUS_FS_MASK) | SSTATUS_FS_CLEAN);
}

// Exception codes
pub const EXC_INST_MISALIGNED: usize = 0;
pub const EXC_INST_ACCESS: usize = 1;
pub const EXC_ILLEGAL_INST: usize = 2;
pub const EXC_BREAKPOINT: usize = 3;
pub const EXC_LOAD_MISALIGNED: usize = 4;
pub const EXC_LOAD_ACCESS: usize = 5;
pub const EXC_STORE_MISALIGNED: usize = 6;
pub const EXC_STORE_ACCESS: usize = 7;
pub const EXC_ECALL_U: usize = 8;
pub const EXC_ECALL_S: usize = 9;
pub const EXC_INST_PAGE_FAULT: usize = 12;
pub const EXC_LOAD_PAGE_FAULT: usize = 13;
pub const EXC_STORE_PAGE_FAULT: usize = 15;

// Interrupt codes
pub const INT_S_SOFT: usize = 1;
pub const INT_S_TIMER: usize = 5;
pub const INT_S_EXTERNAL: usize = 9;

pub fn cause_name(scause: usize) -> &'static str {
    let code = scause & !(1 << 63);
    if scause >> 63 == 1 {
        match code {
            INT_S_SOFT => "supervisor software interrupt",
            INT_S_TIMER => "supervisor timer interrupt",
            INT_S_EXTERNAL => "supervisor external interrupt",
            _ => "unknown interrupt",
        }
    } else {
        match code {
            EXC_INST_MISALIGNED => "instruction address misaligned",
            EXC_INST_ACCESS => "instruction access fault",
            EXC_ILLEGAL_INST => "illegal instruction",
            EXC_BREAKPOINT => "breakpoint",
            EXC_LOAD_MISALIGNED => "load address misaligned",
            EXC_LOAD_ACCESS => "load access fault",
            EXC_STORE_MISALIGNED => "store address misaligned",
            EXC_STORE_ACCESS => "store access fault",
            EXC_ECALL_U => "ecall from U-mode",
            EXC_ECALL_S => "ecall from S-mode",
            EXC_INST_PAGE_FAULT => "instruction page fault",
            EXC_LOAD_PAGE_FAULT => "load page fault",
            EXC_STORE_PAGE_FAULT => "store page fault",
            _ => "unknown exception",
        }
    }
}

// ---------------------------------------------------------------------------
// Per-hart emergency stacks for kernel exceptions
// ---------------------------------------------------------------------------

const EMERG_STACK_SIZE: usize = 16 * 1024;

#[repr(C, align(16))]
struct EmergencyStacks([[u8; EMERG_STACK_SIZE]; MAX_CPUS]);

static mut EMERGENCY_STACKS: EmergencyStacks = EmergencyStacks([[0; EMERG_STACK_SIZE]; MAX_CPUS]);

pub fn emergency_stack_top(hart: usize) -> usize {
    core::ptr::addr_of!(EMERGENCY_STACKS) as usize + (hart + 1) * EMERG_STACK_SIZE
}

// ---------------------------------------------------------------------------
// Assembly: vectors and the return path
// ---------------------------------------------------------------------------

global_asm!(
    r#"
    .section .text
    .balign 4
    .global user_vec
user_vec:
    csrrw a0, sscratch, a0          # a0 = &TrapFrame, sscratch = user a0
    sd    x1,    8(a0)
    sd    x2,   16(a0)
    sd    x3,   24(a0)
    sd    x4,   32(a0)
    sd    x5,   40(a0)
    sd    x6,   48(a0)
    sd    x7,   56(a0)
    sd    x8,   64(a0)
    sd    x9,   72(a0)
    sd    x11,  88(a0)
    sd    x12,  96(a0)
    sd    x13, 104(a0)
    sd    x14, 112(a0)
    sd    x15, 120(a0)
    sd    x16, 128(a0)
    sd    x17, 136(a0)
    sd    x18, 144(a0)
    sd    x19, 152(a0)
    sd    x20, 160(a0)
    sd    x21, 168(a0)
    sd    x22, 176(a0)
    sd    x23, 184(a0)
    sd    x24, 192(a0)
    sd    x25, 200(a0)
    sd    x26, 208(a0)
    sd    x27, 216(a0)
    sd    x28, 224(a0)
    sd    x29, 232(a0)
    sd    x30, 240(a0)
    sd    x31, 248(a0)
    csrr  t0, sscratch
    sd    t0,   80(a0)              # user a0
    csrr  t0, sepc
    sd    t0,  256(a0)
    ld    sp,  264(a0)              # this thread's kernel stack
    ld    tp,  272(a0)              # hart id
    ld    t0,  280(a0)              # this hart's emergency stack
    csrw  sscratch, t0
    la    t0, kernel_vec            # from now on, traps are kernel traps
    csrw  stvec, t0
    li    s0, 0                     # end of the frame-pointer chain
    call  user_trap                 # user_trap(a0 = tf), never returns

    .balign 4
    .global user_ret
user_ret:                           # user_ret(a0 = tf) -> !
    csrw  sscratch, a0
    ld    t0,  256(a0)
    csrw  sepc, t0
    ld    x1,    8(a0)
    ld    x2,   16(a0)
    ld    x3,   24(a0)
    ld    x4,   32(a0)
    ld    x5,   40(a0)
    ld    x6,   48(a0)
    ld    x7,   56(a0)
    ld    x8,   64(a0)
    ld    x9,   72(a0)
    ld    x11,  88(a0)
    ld    x12,  96(a0)
    ld    x13, 104(a0)
    ld    x14, 112(a0)
    ld    x15, 120(a0)
    ld    x16, 128(a0)
    ld    x17, 136(a0)
    ld    x18, 144(a0)
    ld    x19, 152(a0)
    ld    x20, 160(a0)
    ld    x21, 168(a0)
    ld    x22, 176(a0)
    ld    x23, 184(a0)
    ld    x24, 192(a0)
    ld    x25, 200(a0)
    ld    x26, 208(a0)
    ld    x27, 216(a0)
    ld    x28, 224(a0)
    ld    x29, 232(a0)
    ld    x30, 240(a0)
    ld    x31, 248(a0)
    ld    x10,  80(a0)
    sret

    .balign 4
    .global kernel_vec
kernel_vec:
    csrrw sp, sscratch, sp          # sp = emergency stack, sscratch = old sp
    sd    t0, -8(sp)
    csrr  t0, scause
    bgez  t0, kernel_exception      # exceptions: stay on the emergency stack
    ld    t0, -8(sp)
    csrrw sp, sscratch, sp          # interrupts: back to the interrupted stack

    addi  sp, sp, -144
    sd    ra,    0(sp)
    sd    gp,    8(sp)
    sd    t0,   16(sp)
    sd    t1,   24(sp)
    sd    t2,   32(sp)
    sd    a0,   40(sp)
    sd    a1,   48(sp)
    sd    a2,   56(sp)
    sd    a3,   64(sp)
    sd    a4,   72(sp)
    sd    a5,   80(sp)
    sd    a6,   88(sp)
    sd    a7,   96(sp)
    sd    t3,  104(sp)
    sd    t4,  112(sp)
    sd    t5,  120(sp)
    sd    t6,  128(sp)
    call  kernel_trap
    ld    ra,    0(sp)
    ld    gp,    8(sp)
    ld    t0,   16(sp)
    ld    t1,   24(sp)
    ld    t2,   32(sp)
    ld    a0,   40(sp)
    ld    a1,   48(sp)
    ld    a2,   56(sp)
    ld    a3,   64(sp)
    ld    a4,   72(sp)
    ld    a5,   80(sp)
    ld    a6,   88(sp)
    ld    a7,   96(sp)
    ld    t3,  104(sp)
    ld    t4,  112(sp)
    ld    t5,  120(sp)
    ld    t6,  128(sp)
    addi  sp, sp, 144
    # tp is not restored on purpose: if this thread was preempted inside
    # kernel_trap it may now be running on a different hart.
    sret

kernel_exception:
    addi  sp, sp, -16
    csrr  a0, sscratch              # the faulting sp
    mv    a1, s0                    # the faulting frame pointer
    call  kernel_fault              # panics
1:  j     1b
    "#
);

extern "C" {
    fn user_vec();
    fn user_ret(tf: *mut TrapFrame) -> !;
    fn kernel_vec();
}

/// Install the kernel trap vector on this hart.
pub fn init_hart() {
    w_stvec(kernel_vec as *const () as usize);
    w_sscratch(emergency_stack_top(cpuid()));
    // Let user programs read `time` (scounteren.TM) and `cycle`/`instret`.
    unsafe { core::arch::asm!("csrw scounteren, {}", in(reg) 7usize) };
    // Turn the FPU on (user programs may use floating point).
    w_sstatus((r_sstatus() & !SSTATUS_FS_MASK) | SSTATUS_FS_INITIAL);
    w_sie(r_sie() | SIE_SEIE | SIE_STIE | SIE_SSIE);
}

// ---------------------------------------------------------------------------
// Traps from user mode
// ---------------------------------------------------------------------------

/// Entered from `user_vec` with interrupts off, on the thread's kernel stack.
#[no_mangle]
extern "C" fn user_trap(tf: &mut TrapFrame) -> ! {
    let scause = r_scause();
    let stval = r_stval();
    save_fp(tf);

    if (scause as isize) < 0 {
        handle_interrupt(scause & 0xff);
    } else {
        match scause {
            EXC_ECALL_U => {
                tf.sepc += 4; // return to the instruction after ecall
                intr_on();
                let ret = crate::syscall::dispatch(tf);
                tf.regs[10] = ret as usize;
            }
            EXC_INST_PAGE_FAULT | EXC_LOAD_PAGE_FAULT | EXC_STORE_PAGE_FAULT => {
                intr_on();
                if let Err(e) = crate::mm::uvm::handle_page_fault(stval, scause) {
                    println!(
                        "{}: segmentation fault: {} at sepc={:#x} addr={:#x} ({})",
                        crate::task::current_name(),
                        cause_name(scause),
                        tf.sepc,
                        stval,
                        e.name()
                    );
                    crate::proc::kill_current(abi::exit::SEGFAULT);
                }
            }
            _ => {
                intr_on();
                println!(
                    "{}: unexpected trap: {} (scause={:#x}) sepc={:#x} stval={:#x}",
                    crate::task::current_name(),
                    cause_name(scause),
                    scause,
                    tf.sepc,
                    stval
                );
                crate::proc::kill_current(abi::exit::KILLED);
            }
        }
    }

    if crate::task::current_killed() {
        crate::proc::exit_killed();
    }
    user_trap_return()
}

/// Return to user mode for the current thread. Never returns.
pub fn user_trap_return() -> ! {
    intr_off();
    let hart = cpuid();
    let (tf, ksp) = crate::task::current_trapframe();
    tf.kernel_sp = ksp;
    tf.kernel_tp = hart;
    tf.kernel_sscratch = emergency_stack_top(hart);

    // Load the process page table (switching satp flushes the TLB).
    let satp = crate::task::current_satp();
    let c = mycpu();
    unsafe {
        let flush = c.tlb_flush.swap(false, Ordering::AcqRel);
        if *c.satp.get() != satp || flush {
            w_satp(satp);
            sfence_vma();
            *c.satp.get() = satp;
        }
    }

    restore_fp(tf);

    // sret: go to user mode (SPP = 0), with interrupts enabled there (SPIE).
    let mut s = r_sstatus();
    s &= !SSTATUS_SPP;
    s |= SSTATUS_SPIE;
    w_sstatus(s);
    w_stvec(user_vec as *const () as usize);
    unsafe { user_ret(tf) }
}

// ---------------------------------------------------------------------------
// Traps from kernel mode
// ---------------------------------------------------------------------------

/// Interrupt while in the kernel (called from `kernel_vec`).
#[no_mangle]
extern "C" fn kernel_trap() {
    let sepc = r_sepc();
    let sstatus = r_sstatus();
    let scause = r_scause();
    if sstatus & SSTATUS_SPP == 0 {
        panic!("kernel_trap: not from supervisor mode");
    }
    if intr_get() {
        panic!("kernel_trap: interrupts enabled");
    }
    handle_interrupt(scause & 0xff);
    // A yield inside handle_interrupt may have run other code that took
    // traps of its own; restore what sret needs.
    w_sepc(sepc);
    w_sstatus(sstatus);
}

/// Exception while in the kernel: always a bug. Runs on the emergency stack.
#[no_mangle]
extern "C" fn kernel_fault(fault_sp: usize, fault_fp: usize) -> ! {
    let scause = r_scause();
    let sepc = r_sepc();
    let stval = r_stval();
    unsafe {
        crate::panic::set_trap_context(crate::panic::TrapContext { scause, sepc, stval });
    }
    crate::console::PANICKED.store(true, Ordering::Relaxed);
    if let Some(slot) = crate::mm::layout::kstack_guard_slot(stval) {
        panic!(
            "kernel stack overflow in task slot {} (sp={:#x}, fault address {:#x}). \
             Deep recursion or a big local array?",
            slot, fault_sp, stval
        );
    }
    println!("\nkernel exception, backtrace of the faulting code:");
    crate::panic::backtrace_from(fault_fp);
    panic!("kernel trap: {} at sepc={:#x} stval={:#x} sp={:#x}", cause_name(scause), sepc, stval, fault_sp);
}

// ---------------------------------------------------------------------------
// Interrupts
// ---------------------------------------------------------------------------

fn handle_interrupt(code: usize) {
    match code {
        INT_S_TIMER => {
            crate::timer::set_next();
            mycpu().ticks.fetch_add(1, Ordering::Relaxed);
            if cpuid() == 0 {
                crate::timer::global_tick();
            }
            crate::task::sched_tick();
        }
        INT_S_SOFT => {
            w_sip(r_sip() & !SIE_SSIE);
            if mycpu().tlb_flush.swap(false, Ordering::AcqRel) {
                sfence_vma();
            }
            crate::mm::tlb::ack();
        }
        INT_S_EXTERNAL => {
            let irq = crate::plic::claim();
            match irq {
                0 => {}
                crate::uart::UART0_IRQ => crate::uart::intr(),
                crate::plic::VIRTIO0 | crate::plic::VIRTIO1 => crate::drivers::virtio_blk::intr(),
                _ => log_warn!("trap", "unexpected device interrupt {}", irq),
            }
            if irq != 0 {
                crate::plic::complete(irq);
            }
        }
        _ => panic!("unexpected interrupt {}", code),
    }
}
