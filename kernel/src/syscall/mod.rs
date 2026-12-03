//! System call dispatch.
//!
//! User code puts the call number in `a7` and arguments in `a0..a5`, then
//! executes `ecall`. `user_trap` lands here; the return value goes back in
//! `a0` (negative = `-errno`). The numbers are in `abi::nr`.
//!
//! System calls never touch user memory directly: they use the helpers below
//! (`copy_in`, `copy_out`, `user_str`), which go through the process's page
//! table and fail with EFAULT on bad pointers.

pub mod file;
pub mod mem;
pub mod proc;

use crate::log_trace;
use crate::trap::TrapFrame;
use abi::{nr, Errno};
use alloc::string::String;

pub type SysResult = Result<usize, Errno>;

pub fn dispatch(tf: &mut TrapFrame) -> isize {
    let n = tf.regs[17];
    let a = [tf.regs[10], tf.regs[11], tf.regs[12], tf.regs[13], tf.regs[14], tf.regs[15]];
    log_trace!("syscall", "tid {} nr={} a0={:#x} a1={:#x} a2={:#x}", crate::task::current_tid(), n, a[0], a[1], a[2]);
    let r: SysResult = match n {
        // processes and threads
        nr::FORK => proc::sys_fork(),
        nr::EXEC => proc::sys_exec(a[0], a[1]),
        nr::EXIT => proc::sys_exit(a[0] as i32),
        nr::WAIT => proc::sys_wait(a[0] as isize, a[1], a[2]),
        nr::KILL => proc::sys_kill(a[0]),
        nr::GETPID => proc::sys_getpid(),
        nr::GETPPID => proc::sys_getppid(),
        nr::GETTID => proc::sys_gettid(),
        nr::YIELD => proc::sys_yield(),
        nr::SLEEP => proc::sys_sleep(a[0]),
        nr::CLOCK => proc::sys_clock(),
        nr::SETPRIORITY => proc::sys_setpriority(a[0], a[1] as isize),
        nr::GETPRIORITY => proc::sys_getpriority(a[0]),
        nr::SHUTDOWN => proc::sys_shutdown(a[0] as i32),
        nr::THREAD_CREATE => proc::sys_thread_create(a[0], a[1], a[2]),
        nr::THREAD_EXIT => proc::sys_thread_exit(a[0] as i32),
        nr::THREAD_JOIN => proc::sys_thread_join(a[0]),
        nr::FUTEX => proc::sys_futex(a[0], a[1], a[2]),
        nr::GETPROCS => proc::sys_getprocs(a[0], a[1]),
        nr::SCHED_STATS => proc::sys_sched_stats(a[0], a[1]),
        nr::SCHED_POLICY => proc::sys_sched_policy(a[0], a[1]),
        proc::KCONFIG => proc::sys_kconfig(a[0], a[1], a[2], a[3]),
        // memory
        nr::SBRK => mem::sys_sbrk(a[0] as isize),
        nr::VMPRINT => mem::sys_vmprint(a[0], a[1]),
        nr::VA2PA => mem::sys_va2pa(a[0]),
        nr::MEMSTAT => mem::sys_memstat(a[0]),
        nr::SET_RSS_LIMIT => mem::sys_set_rss_limit(a[0]),
        // files
        nr::READ => file::sys_read(a[0], a[1], a[2]),
        nr::WRITE => file::sys_write(a[0], a[1], a[2]),
        nr::OPEN => file::sys_open(a[0], a[1]),
        nr::CLOSE => file::sys_close(a[0]),
        nr::DUP => file::sys_dup(a[0]),
        nr::DUP2 => file::sys_dup2(a[0], a[1]),
        nr::PIPE => file::sys_pipe(a[0]),
        nr::FSTAT => file::sys_fstat(a[0], a[1]),
        nr::GETDENTS => file::sys_getdents(a[0], a[1], a[2]),
        nr::LSEEK => file::sys_lseek(a[0], a[1] as isize, a[2]),
        nr::MKDIR => file::sys_mkdir(a[0]),
        nr::MKNOD => file::sys_mknod(a[0], a[1]),
        nr::UNLINK => file::sys_unlink(a[0]),
        nr::LINK => file::sys_link(a[0], a[1]),
        nr::SYMLINK => file::sys_symlink(a[0], a[1]),
        nr::READLINK => file::sys_readlink(a[0], a[1], a[2]),
        nr::CHDIR => file::sys_chdir(a[0]),
        nr::GETCWD => file::sys_getcwd(a[0], a[1]),
        nr::FSSTAT => file::sys_fsstat(a[0]),
        nr::SYNC => file::sys_sync(),
        _ => {
            crate::log_debug!("syscall", "unknown syscall #{} from tid {}", n, crate::task::current_tid());
            Err(Errno::ENOSYS)
        }
    };
    match r {
        Ok(v) => v as isize,
        Err(e) => e.as_ret(),
    }
}

// ---------------------------------------------------------------------------
// Helpers for touching user memory
// ---------------------------------------------------------------------------

/// Copy `src` to user address `dst` in the calling process.
pub fn copy_out(dst: usize, src: &[u8]) -> Result<(), Errno> {
    let p = crate::task::current_process();
    let mut mm = p.mm.lock();
    mm.copy_out(dst, src)
}

/// Copy from user address `src` into `dst`.
pub fn copy_in(dst: &mut [u8], src: usize) -> Result<(), Errno> {
    let p = crate::task::current_process();
    let mut mm = p.mm.lock();
    mm.copy_in(dst, src)
}

/// Copy a plain-old-data struct to user memory.
pub fn put<T: Copy>(dst: usize, v: &T) -> Result<(), Errno> {
    let p = crate::task::current_process();
    let mut mm = p.mm.lock();
    mm.write_val(dst, v)
}

/// Copy a plain-old-data struct from user memory.
pub fn get<T: Copy>(src: usize) -> Result<T, Errno> {
    let p = crate::task::current_process();
    let mut mm = p.mm.lock();
    mm.read_val(src)
}

/// A NUL-terminated string (e.g. a path) from user memory.
pub fn user_str(src: usize) -> Result<String, Errno> {
    let p = crate::task::current_process();
    let mut mm = p.mm.lock();
    mm.copy_in_str(src, abi::limits::MAXPATH)
}
