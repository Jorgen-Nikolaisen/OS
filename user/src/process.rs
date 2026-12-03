//! Processes, time and scheduling.

use crate::syscall::*;
use abi::{nr, Errno};
use alloc::string::String;
use alloc::vec::Vec;

/// Create a child process. Returns `Ok(0)` in the child and `Ok(pid)` in
/// the parent.
pub fn fork() -> Result<usize, Errno> {
    ret(syscall0(nr::FORK))
}

/// Replace this program with `path`, passing `args` (args[0] is the
/// program name by convention). Only returns on failure.
pub fn exec(path: &str, args: &[&str]) -> Errno {
    let mut cpath: Vec<u8> = Vec::from(path.as_bytes());
    cpath.push(0);
    let cargs: Vec<Vec<u8>> = args
        .iter()
        .map(|a| {
            let mut v = Vec::from(a.as_bytes());
            v.push(0);
            v
        })
        .collect();
    let mut ptrs: Vec<usize> = cargs.iter().map(|a| a.as_ptr() as usize).collect();
    ptrs.push(0);
    match ret(syscall2(nr::EXEC, cpath.as_ptr() as usize, ptrs.as_ptr() as usize)) {
        Ok(_) => unreachable!("exec returned success"),
        Err(e) => e,
    }
}

/// fork + exec; returns the child's pid.
pub fn spawn(path: &str, args: &[&str]) -> Result<usize, Errno> {
    let pid = fork()?;
    if pid == 0 {
        let e = exec(path, args);
        crate::eprintln!("{}: {}", path, e);
        exit(127);
    }
    Ok(pid)
}

/// Wait for any child to exit: (pid, exit status).
pub fn wait() -> Result<(usize, i32), Errno> {
    let mut status: i32 = 0;
    let pid = ret(syscall3(nr::WAIT, usize::MAX, &mut status as *mut i32 as usize, 0))?;
    Ok((pid, status))
}

/// Wait for child `pid` (or any child if `pid` is None). With `nohang`,
/// returns Ok(None) instead of blocking if it has not exited yet.
pub fn waitpid(pid: Option<usize>, nohang: bool) -> Result<Option<(usize, i32)>, Errno> {
    let mut status: i32 = 0;
    let p = pid.unwrap_or(usize::MAX);
    let opts = if nohang { abi::wait::WNOHANG } else { 0 };
    let r = ret(syscall3(nr::WAIT, p, &mut status as *mut i32 as usize, opts))?;
    if r == 0 {
        Ok(None)
    } else {
        Ok(Some((r, status)))
    }
}

pub use crate::syscall::exit;

pub fn getpid() -> usize {
    syscall0(nr::GETPID) as usize
}

pub fn getppid() -> usize {
    syscall0(nr::GETPPID) as usize
}

pub fn gettid() -> usize {
    syscall0(nr::GETTID) as usize
}

pub fn kill(pid: usize) -> Result<(), Errno> {
    ret(syscall1(nr::KILL, pid)).map(|_| ())
}

pub use crate::syscall::yield_now;

/// Sleep for `ms` milliseconds.
pub fn sleep_ms(ms: u64) -> Result<(), Errno> {
    ret(syscall1(nr::SLEEP, ms as usize)).map(|_| ())
}

/// Microseconds since boot.
pub fn time_us() -> u64 {
    syscall0(nr::CLOCK) as u64
}

/// Set the nice value of process `pid` (0 = this process): -20 ..= 19.
pub fn set_nice(pid: usize, nice: i32) -> Result<(), Errno> {
    ret(syscall2(nr::SETPRIORITY, pid, nice as isize as usize)).map(|_| ())
}

pub fn get_nice(pid: usize) -> Result<i32, Errno> {
    ret(syscall1(nr::GETPRIORITY, pid)).map(|v| v as i32 - 20)
}

/// Power off the machine (used by test runs).
pub fn shutdown(code: i32) -> ! {
    syscall1(nr::SHUTDOWN, code as usize);
    unreachable!()
}

/// Scheduling statistics of thread `tid` (0 = the caller). Lab 1, tier 2.
pub fn sched_stats(tid: usize) -> Result<abi::TaskStats, Errno> {
    let mut st = abi::TaskStats::default();
    ret(syscall2(nr::SCHED_STATS, tid, &mut st as *mut _ as usize))?;
    Ok(st)
}

/// Name of the kernel's scheduling policy, e.g. "rr".
pub fn sched_policy() -> String {
    let mut buf = [0u8; 32];
    let n = ret(syscall2(nr::SCHED_POLICY, buf.as_mut_ptr() as usize, buf.len())).unwrap_or(0);
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// One row per thread in the system.
pub fn getprocs() -> Vec<abi::ProcInfo> {
    let mut v = alloc::vec![abi::ProcInfo::zeroed(); 64];
    let n = ret(syscall2(nr::GETPROCS, v.as_mut_ptr() as usize, v.len())).unwrap_or(0);
    v.truncate(n);
    v
}

pub fn memstat() -> abi::MemStat {
    let mut st = abi::MemStat::default();
    let _ = syscall1(nr::MEMSTAT, &mut st as *mut _ as usize);
    st
}

/// Print this process's page table on the console (Lab 2, tier 1).
pub fn vmprint() -> Result<(), Errno> {
    ret(syscall2(nr::VMPRINT, 0, 0)).map(|_| ())
}

/// This process's page table dump as text (Lab 2, tier 1).
pub fn vmprint_string() -> Result<String, Errno> {
    let mut buf = alloc::vec![0u8; 16 * 1024];
    loop {
        let n = ret(syscall2(nr::VMPRINT, buf.as_mut_ptr() as usize, buf.len()))?;
        if n <= buf.len() {
            buf.truncate(n);
            return Ok(String::from_utf8_lossy(&buf).into_owned());
        }
        // the dump was longer than the buffer: retry with enough room
        buf.resize(n + 4096, 0);
    }
}

/// Physical address behind virtual address `va` (Lab 2, tier 1).
pub fn va2pa(va: usize) -> Result<usize, Errno> {
    ret(syscall1(nr::VA2PA, va))
}

/// Limit this process to `pages` resident pages (Lab 2, tier 4).
pub fn set_rss_limit(pages: usize) -> Result<(), Errno> {
    ret(syscall1(nr::SET_RSS_LIMIT, pages)).map(|_| ())
}

/// Value of kernel boot option `key`, if set.
pub fn kconfig(key: &str) -> Option<String> {
    let mut buf = [0u8; 64];
    let n = crate::syscall::kconfig(key, &mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf[..n]).into_owned())
}

/// Human readable description of an exit status.
pub fn describe_status(status: i32) -> Option<&'static str> {
    match status {
        abi::exit::SEGFAULT => Some("segmentation fault"),
        abi::exit::KILLED => Some("killed"),
        abi::exit::PANIC => Some("panicked"),
        _ => None,
    }
}
