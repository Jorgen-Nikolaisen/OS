//! Calls from the S-mode kernel into the M-mode firmware in `boot.rs`.
//! (Same calling convention as the RISC-V SBI legacy extensions.)

use core::arch::asm;

const SET_TIMER: usize = 0;
const SEND_IPI: usize = 4;

fn ecall(func: usize, arg: usize) -> isize {
    let ret: isize;
    unsafe {
        asm!("ecall", inlateout("a0") arg as isize => ret, in("a7") func);
    }
    ret
}

/// Program this hart's timer to fire at absolute `mtime` value `when`.
/// Also clears a pending supervisor timer interrupt.
pub fn set_timer(when: u64) {
    ecall(SET_TIMER, when as usize);
}

/// Send a software interrupt (IPI) to every hart whose bit is set in `mask`.
pub fn send_ipi(mask: usize) {
    ecall(SEND_IPI, mask);
}
