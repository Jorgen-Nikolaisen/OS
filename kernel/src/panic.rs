//! Kernel panic handler: prints the message, the trap that caused it (if
//! any), a frame-pointer backtrace, then powers QEMU off with exit code 101.
//!
//! Turn backtrace addresses into source lines with:
//!     make addr2line ADDRS="0x80001234 0x80005678"

use crate::uart::Uart;
use core::fmt::Write;
use core::panic::PanicInfo;
use core::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy)]
pub struct TrapContext {
    pub scause: usize,
    pub sepc: usize,
    pub stval: usize,
}

static mut LAST_TRAP: Option<TrapContext> = None;

/// Remember the trap that is about to cause a panic (printed by the handler).
pub unsafe fn set_trap_context(ctx: TrapContext) {
    core::ptr::write(core::ptr::addr_of_mut!(LAST_TRAP), Some(ctx));
}

static IN_PANIC: AtomicBool = AtomicBool::new(false);

/// Can we safely read a stack word at `addr`?
fn readable(addr: usize) -> bool {
    addr % 8 == 0
        && ((0x8000_0000..0x8000_0000 + (1 << 30)).contains(&addr)
            || crate::mm::layout::is_kstack_addr(addr))
}

/// Print a backtrace by following saved frame pointers, starting at `fp`.
pub fn backtrace_from(fp: usize) {
    let mut uart = Uart::new();
    let _ = writeln!(uart, "backtrace:");
    let mut fp = fp;
    for _ in 0..32 {
        if fp == 0 || !readable(fp - 16) {
            break;
        }
        let ra = unsafe { *((fp - 8) as *const usize) };
        let prev = unsafe { *((fp - 16) as *const usize) };
        if ra == 0 {
            break;
        }
        let _ = writeln!(uart, "  {:#x}", ra.wrapping_sub(4));
        if prev <= fp {
            // stacks grow down: callers' frames are at higher addresses
            break;
        }
        fp = prev;
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    crate::riscv::intr_off();
    crate::console::PANICKED.store(true, Ordering::Relaxed);
    let mut uart = Uart::new();
    if IN_PANIC.swap(true, Ordering::SeqCst) {
        // another hart (or a nested panic) is already reporting; just stop
        let _ = writeln!(uart, "\n(nested panic on hart {}: {})", crate::riscv::r_tp(), info.message());
        crate::qemu_exit::exit_failure(101);
    }

    let fp = crate::riscv::r_fp();
    let sp: usize;
    let ra: usize;
    unsafe {
        core::arch::asm!("mv {}, sp", out(reg) sp);
        core::arch::asm!("mv {}, ra", out(reg) ra);
    }

    let _ = writeln!(uart, "\n=== KERNEL PANIC (hart {}) ===", crate::riscv::r_tp());
    let _ = writeln!(uart, "{}", info);
    let _ = writeln!(uart, "ra:      {:#018x}", ra);
    let _ = writeln!(uart, "sp:      {:#018x}", sp);
    let _ = writeln!(uart, "sstatus: {:#018x}", crate::riscv::r_sstatus());
    let tid = crate::task::current_tid_nolock();
    if tid != 0 {
        let _ = writeln!(uart, "thread:  tid {}", tid);
    }

    if let Some(ctx) = unsafe { core::ptr::read(core::ptr::addr_of!(LAST_TRAP)) } {
        let _ = writeln!(uart, "--- triggering trap ---");
        let _ = writeln!(uart, "scause: {:#x} ({})", ctx.scause, crate::trap::cause_name(ctx.scause));
        let _ = writeln!(uart, "sepc:   {:#x}", ctx.sepc);
        let _ = writeln!(uart, "stval:  {:#x}", ctx.stval);
    }
    backtrace_from(fp);

    crate::qemu_exit::exit_failure(101);
}
