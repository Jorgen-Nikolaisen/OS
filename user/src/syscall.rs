//! Raw system calls. Prefer the safe wrappers in the other modules.

use abi::{nr, Errno};
use core::arch::asm;

#[inline(always)]
pub fn syscall0(n: usize) -> isize {
    let ret: isize;
    unsafe { asm!("ecall", lateout("a0") ret, in("a7") n, options(nostack)) };
    ret
}

#[inline(always)]
pub fn syscall1(n: usize, a0: usize) -> isize {
    let ret: isize;
    unsafe { asm!("ecall", inlateout("a0") a0 => ret, in("a7") n, options(nostack)) };
    ret
}

#[inline(always)]
pub fn syscall2(n: usize, a0: usize, a1: usize) -> isize {
    let ret: isize;
    unsafe { asm!("ecall", inlateout("a0") a0 => ret, in("a1") a1, in("a7") n, options(nostack)) };
    ret
}

#[inline(always)]
pub fn syscall3(n: usize, a0: usize, a1: usize, a2: usize) -> isize {
    let ret: isize;
    unsafe { asm!("ecall", inlateout("a0") a0 => ret, in("a1") a1, in("a2") a2, in("a7") n, options(nostack)) };
    ret
}

#[inline(always)]
pub fn syscall4(n: usize, a0: usize, a1: usize, a2: usize, a3: usize) -> isize {
    let ret: isize;
    unsafe {
        asm!("ecall", inlateout("a0") a0 => ret, in("a1") a1, in("a2") a2, in("a3") a3, in("a7") n,
             options(nostack))
    };
    ret
}

/// Turn a raw return value into a Result.
#[inline]
pub fn ret(r: isize) -> Result<usize, Errno> {
    Errno::from_ret(r)
}

// ---- thin typed wrappers used throughout the library ----

pub fn read(fd: usize, buf: &mut [u8]) -> Result<usize, Errno> {
    ret(syscall3(nr::READ, fd, buf.as_mut_ptr() as usize, buf.len()))
}

pub fn write(fd: usize, buf: &[u8]) -> Result<usize, Errno> {
    ret(syscall3(nr::WRITE, fd, buf.as_ptr() as usize, buf.len()))
}

pub fn close(fd: usize) -> Result<usize, Errno> {
    ret(syscall1(nr::CLOSE, fd))
}

pub fn exit(code: i32) -> ! {
    syscall1(nr::EXIT, code as usize);
    unreachable!("exit returned")
}

pub fn sbrk(incr: isize) -> Result<usize, Errno> {
    ret(syscall1(nr::SBRK, incr as usize))
}

pub fn yield_now() {
    syscall0(nr::YIELD);
}

pub fn futex_wait(addr: &core::sync::atomic::AtomicU32, expected: u32) -> Result<usize, Errno> {
    ret(syscall3(nr::FUTEX, addr as *const _ as usize, abi::futex::WAIT, expected as usize))
}

pub fn futex_wake(addr: &core::sync::atomic::AtomicU32, n: u32) -> Result<usize, Errno> {
    ret(syscall3(nr::FUTEX, addr as *const _ as usize, abi::futex::WAKE, n as usize))
}

/// Read kernel boot option `key` into `buf`; returns its length.
pub fn kconfig(key: &str, buf: &mut [u8]) -> Result<usize, Errno> {
    const KCONFIG: usize = 513;
    ret(syscall4(KCONFIG, key.as_ptr() as usize, key.len(), buf.as_mut_ptr() as usize, buf.len()))
}
