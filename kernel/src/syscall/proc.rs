//! Process, thread, scheduling and time system calls.

use super::{copy_out, get, put, user_str, SysResult};
use crate::task;
use abi::Errno;
use alloc::string::String;
use alloc::vec::Vec;

/// kconfig(key, keylen, buf, buflen) -> len: read a boot option
/// (e.g. the user-space allocator reads "malloc"). Niko-specific.
pub const KCONFIG: usize = 513;

pub fn sys_fork() -> SysResult {
    crate::proc::fork()
}

pub fn sys_exec(path: usize, argv: usize) -> SysResult {
    let path = user_str(path)?;
    let mut args: Vec<String> = Vec::new();
    loop {
        if args.len() > abi::limits::MAXARG {
            return Err(Errno::E2BIG);
        }
        let ptr: usize = get(argv + args.len() * 8)?;
        if ptr == 0 {
            break;
        }
        args.push(user_str(ptr)?);
    }
    crate::proc::exec::exec(&path, &args)
}

pub fn sys_exit(status: i32) -> SysResult {
    crate::proc::exit_process(status)
}

pub fn sys_wait(pid: isize, status_ptr: usize, options: usize) -> SysResult {
    let (cpid, status) = crate::proc::wait(pid, options)?;
    if status_ptr != 0 && cpid != 0 {
        put(status_ptr, &status)?;
    }
    Ok(cpid)
}

pub fn sys_kill(pid: usize) -> SysResult {
    crate::proc::kill(pid)?;
    Ok(0)
}

pub fn sys_getpid() -> SysResult {
    Ok(task::current_process().pid)
}

pub fn sys_getppid() -> SysResult {
    Ok(task::current_process().ppid())
}

pub fn sys_gettid() -> SysResult {
    Ok(task::current_tid())
}

pub fn sys_yield() -> SysResult {
    task::yield_now();
    Ok(0)
}

/// sleep(ms)
pub fn sys_sleep(ms: usize) -> SysResult {
    crate::timer::sleep_us(ms as u64 * 1000)?;
    Ok(0)
}

/// Microseconds since boot.
pub fn sys_clock() -> SysResult {
    Ok(crate::timer::now_us() as usize)
}

/// setpriority(pid, nice): 0 = the calling process. Applies to all threads.
pub fn sys_setpriority(pid: usize, nice: isize) -> SysResult {
    let p = if pid == 0 { task::current_process() } else { crate::proc::find(pid).ok_or(Errno::ESRCH)? };
    let nice = (nice as i32).clamp(abi::limits::NICE_MIN, abi::limits::NICE_MAX);
    let g = crate::proc::WAIT_LOCK.lock();
    for &slot in p.rel(&g).threads.iter() {
        task::set_nice(task::task(slot), nice);
    }
    Ok(0)
}

/// getpriority(pid) -> nice + 20 (always >= 0, like Linux's raw syscall).
pub fn sys_getpriority(pid: usize) -> SysResult {
    let p = if pid == 0 { task::current_process() } else { crate::proc::find(pid).ok_or(Errno::ESRCH)? };
    let t = task::by_tid(p.pid).ok_or(Errno::ESRCH)?;
    Ok((task::nice_of(t) + 20) as usize)
}

pub fn sys_shutdown(status: i32) -> SysResult {
    crate::println!("[shutdown] status {}", status);
    crate::qemu_exit::shutdown(status)
}

pub fn sys_thread_create(entry: usize, arg: usize, stack_top: usize) -> SysResult {
    crate::proc::thread_create(entry, arg, stack_top)
}

pub fn sys_thread_exit(code: i32) -> SysResult {
    crate::proc::exit_thread(code)
}

pub fn sys_thread_join(tid: usize) -> SysResult {
    let code = crate::proc::thread_join(tid)?;
    Ok(code as u32 as usize)
}

pub fn sys_futex(addr: usize, op: usize, val: usize) -> SysResult {
    match op {
        abi::futex::WAIT => crate::proc::futex::wait(addr, val as u32),
        abi::futex::WAKE => crate::proc::futex::wake(addr, val),
        _ => Err(Errno::EINVAL),
    }
}

/// getprocs(buf, max): fill `buf` with up to `max` ProcInfo rows.
pub fn sys_getprocs(buf: usize, max: usize) -> SysResult {
    let rows = task::snapshot();
    let n = rows.len().min(max);
    for (i, row) in rows.iter().take(n).enumerate() {
        put(buf + i * core::mem::size_of::<abi::ProcInfo>(), row)?;
    }
    Ok(n)
}

/// sched_stats(tid, *TaskStats): scheduling statistics of thread `tid`
/// (0 = the caller).
///
/// Lab 1, tier 2. The kernel already keeps the numbers (see
/// `task::stats_of`); this call must find the thread and copy its
/// statistics out to user memory.
pub fn sys_sched_stats(tid: usize, out: usize) -> SysResult {
    // BEGIN SOLUTION
    let t = if tid == 0 { task::current() } else { task::by_tid(tid).ok_or(Errno::ESRCH)? };
    let st = task::stats_of(t);
    put(out, &st)?;
    Ok(0)
    // END SOLUTION
    // STUDENT: let _ = (tid, out, put::<u8>);
    // STUDENT: Err(Errno::ENOSYS) // TODO (Lab 1, tier 2)
}

/// sched_policy(buf, len): name of the active scheduling policy.
pub fn sys_sched_policy(buf: usize, len: usize) -> SysResult {
    let name = task::policy_name().as_bytes();
    let n = name.len().min(len);
    copy_out(buf, &name[..n])?;
    Ok(n)
}

pub fn sys_kconfig(key: usize, keylen: usize, buf: usize, buflen: usize) -> SysResult {
    let mut k = alloc::vec![0u8; keylen.min(64)];
    super::copy_in(&mut k, key)?;
    let k = core::str::from_utf8(&k).map_err(|_| Errno::EINVAL)?;
    let v = crate::config::get(k).ok_or(Errno::ENOENT)?;
    let n = v.len().min(buflen);
    copy_out(buf, &v.as_bytes()[..n])?;
    Ok(n)
}
