//! usertests: the system test suite for the base OS (no lab features).
//!
//!     usertests            run everything
//!     usertests pipe fork  run tests whose name contains "pipe" or "fork"
//!
//! Every test runs in its own child process (see user_lib::test).
#![no_std]
#![no_main]

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use user_lib::abi::{self, Errno};
use user_lib::fs::{self, pipe, File};
use user_lib::prelude::*;
use user_lib::process::*;
use user_lib::syscall;
use user_lib::test::{self, TestResult};
use user_lib::thread;

// ---------------------------------------------------------------------------
// processes
// ---------------------------------------------------------------------------

fn fork_wait() -> TestResult {
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        exit(42);
    }
    let (p, st) = try_or!(wait(), "wait");
    ensure_eq!(p, pid, "wait returned the wrong pid");
    ensure_eq!(st, 42, "exit status");
    Ok(())
}

fn fork_many() -> TestResult {
    let mut pids = Vec::new();
    for i in 0..20 {
        let pid = try_or!(fork(), "fork #{}", i);
        if pid == 0 {
            exit(i);
        }
        pids.push(pid);
    }
    let mut seen = Vec::new();
    for _ in 0..20 {
        let (p, st) = try_or!(wait(), "wait");
        let i = pids.iter().position(|&x| x == p);
        ensure!(i.is_some(), "wait returned unknown pid {}", p);
        ensure_eq!(st, i.unwrap() as i32, "status of child {}", p);
        seen.push(p);
    }
    ensure!(wait().is_err(), "a 21st wait should fail with ECHILD");
    Ok(())
}

fn wait_without_children() -> TestResult {
    match wait() {
        Err(Errno::ECHILD) => Ok(()),
        other => Err(format!("expected ECHILD, got {:?}", other)),
    }
}

fn waitpid_specific() -> TestResult {
    let a = try_or!(fork(), "fork");
    if a == 0 {
        let _ = sleep_ms(30);
        exit(1);
    }
    let b = try_or!(fork(), "fork");
    if b == 0 {
        exit(2);
    }
    let r = try_or!(waitpid(Some(a), false), "waitpid");
    ensure_eq!(r, Some((a, 1)), "waitpid(a)");
    let r = try_or!(waitpid(Some(b), false), "waitpid");
    ensure_eq!(r, Some((b, 2)), "waitpid(b)");
    Ok(())
}

fn waitpid_nohang() -> TestResult {
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        let _ = sleep_ms(100);
        exit(0);
    }
    let r = try_or!(waitpid(Some(pid), true), "waitpid nohang");
    ensure!(r.is_none(), "child cannot have exited yet");
    let r = try_or!(waitpid(Some(pid), false), "waitpid");
    ensure_eq!(r, Some((pid, 0)), "waitpid");
    Ok(())
}

fn pids_and_parents() -> TestResult {
    let me = getpid();
    let (r, w) = try_or!(pipe(), "pipe");
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        let msg = format!("{} {}", getpid(), getppid());
        let _ = w.write_all(msg.as_bytes());
        exit(0);
    }
    drop(w);
    let s = try_or!(r.read_to_string(), "read");
    let _ = wait();
    let v: Vec<usize> = s.split(' ').filter_map(|x| x.parse().ok()).collect();
    ensure_eq!(v.len(), 2, "child message '{}'", s);
    ensure_eq!(v[0], pid, "child's getpid() vs fork() result");
    ensure_eq!(v[1], me, "child's getppid()");
    ensure!(me != pid, "parent and child have the same pid");
    Ok(())
}

static mut GLOBAL: u64 = 1;

fn fork_memory_isolation() -> TestResult {
    let mut local = vec![7u8; 10_000];
    unsafe { core::ptr::write_volatile(core::ptr::addr_of_mut!(GLOBAL), 1) };
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        unsafe { core::ptr::write_volatile(core::ptr::addr_of_mut!(GLOBAL), 99) };
        for b in local.iter_mut() {
            *b = 0;
        }
        exit(0);
    }
    let _ = wait();
    let g = unsafe { core::ptr::read_volatile(core::ptr::addr_of!(GLOBAL)) };
    ensure_eq!(g, 1, "child's write to a global leaked into the parent");
    ensure!(local.iter().all(|&b| b == 7), "child's write to the heap leaked into the parent");
    local[0] = 1;
    Ok(())
}

fn kill_child() -> TestResult {
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        // A busy child. It yields because the base scheduler (FIFO) never
        // preempts: on one CPU a pure spin loop would starve the parent.
        loop {
            yield_now();
        }
    }
    let _ = sleep_ms(20);
    try_or!(kill(pid), "kill");
    let (p, st) = try_or!(wait(), "wait");
    ensure_eq!(p, pid, "pid");
    ensure_eq!(st, abi::exit::KILLED, "status of a killed process");
    Ok(())
}

fn kill_sleeping_child() -> TestResult {
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        let _ = sleep_ms(100_000);
        exit(0);
    }
    let _ = sleep_ms(20);
    try_or!(kill(pid), "kill");
    let t0 = time_us();
    let (_, st) = try_or!(wait(), "wait");
    ensure!(time_us() - t0 < 2_000_000, "kill did not wake the sleeping child");
    ensure_eq!(st, abi::exit::KILLED, "status");
    Ok(())
}

fn kill_nonexistent() -> TestResult {
    ensure!(kill(99_999).is_err(), "kill of a nonexistent pid should fail");
    Ok(())
}

fn segfault_kills_child() -> TestResult {
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        unsafe { core::ptr::write_volatile(0x10 as *mut u64, 1) };
        exit(0);
    }
    let (_, st) = try_or!(wait(), "wait");
    ensure_eq!(st, abi::exit::SEGFAULT, "status after a null-pointer write");
    Ok(())
}

fn kernel_memory_protected() -> TestResult {
    // User code must not be able to read the kernel (identity-mapped RAM).
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        let v = unsafe { core::ptr::read_volatile(0x8000_0000 as *const u64) };
        exit(v as i32 & 0x7f);
    }
    let (_, st) = try_or!(wait(), "wait");
    ensure_eq!(st, abi::exit::SEGFAULT, "reading kernel memory should segfault");
    Ok(())
}

#[allow(unconditional_recursion)]
fn recurse(n: u64) -> u64 {
    let buf = [n; 64];
    core::hint::black_box(&buf);
    recurse(n + 1) + buf[3]
}

fn stack_overflow_segfaults() -> TestResult {
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        recurse(0);
        exit(0);
    }
    let (_, st) = try_or!(wait(), "wait");
    ensure_eq!(st, abi::exit::SEGFAULT, "running off the stack should hit the guard page");
    Ok(())
}

fn exit_status_values() -> TestResult {
    for code in [0, 1, 7, 100, 255] {
        let pid = try_or!(fork(), "fork");
        if pid == 0 {
            exit(code);
        }
        let (_, st) = try_or!(wait(), "wait");
        ensure_eq!(st, code, "exit status");
    }
    Ok(())
}

fn orphans_are_reaped() -> TestResult {
    // A child that forks grandchildren and exits immediately: init must
    // adopt and reap the grandchildren (otherwise we would run out of slots).
    for _ in 0..5 {
        let pid = try_or!(fork(), "fork");
        if pid == 0 {
            for _ in 0..4 {
                if let Ok(0) = fork() {
                    let _ = sleep_ms(10);
                    exit(0);
                }
            }
            exit(0);
        }
        let _ = wait();
    }
    let _ = sleep_ms(100);
    // all 20 grandchildren should be gone by now; fork still works
    let pid = try_or!(fork(), "fork after orphans");
    if pid == 0 {
        exit(0);
    }
    let _ = wait();
    Ok(())
}

fn fork_until_limit() -> TestResult {
    // Fork until the kernel says no; it must fail cleanly, not crash.
    let mut n = 0;
    loop {
        match fork() {
            Ok(0) => {
                let _ = sleep_ms(200);
                exit(0);
            }
            Ok(_) => n += 1,
            Err(_) => break,
        }
        if n > 200 {
            return Err("fork never failed".into());
        }
    }
    for _ in 0..n {
        let _ = wait();
    }
    ensure!(n > 10, "could only fork {} processes", n);
    Ok(())
}

// ---------------------------------------------------------------------------
// time and scheduling
// ---------------------------------------------------------------------------

fn sleep_duration() -> TestResult {
    let t0 = time_us();
    try_or!(sleep_ms(50), "sleep");
    let dt = time_us() - t0;
    ensure!(dt >= 50_000, "slept only {} us", dt);
    ensure!(dt < 1_000_000, "slept {} us for a 50 ms sleep", dt);
    Ok(())
}

fn clock_monotonic() -> TestResult {
    let mut last = time_us();
    for _ in 0..1000 {
        let t = time_us();
        ensure!(t >= last, "clock went backwards");
        last = t;
    }
    Ok(())
}

fn yield_returns() -> TestResult {
    for _ in 0..100 {
        yield_now();
    }
    Ok(())
}

fn nice_roundtrip() -> TestResult {
    try_or!(set_nice(0, 5), "set_nice");
    ensure_eq!(try_or!(get_nice(0), "get_nice"), 5, "nice value");
    try_or!(set_nice(0, 100), "set_nice clamps");
    ensure_eq!(try_or!(get_nice(0), "get_nice"), 19, "nice is clamped to 19");
    try_or!(set_nice(0, 0), "set_nice");
    Ok(())
}

fn getprocs_lists_me() -> TestResult {
    let me = getpid();
    let rows = getprocs();
    ensure!(rows.iter().any(|r| r.pid as usize == me && r.state == abi::pstate::RUNNING), "getprocs does not list us as running");
    ensure!(rows.iter().any(|r| r.pid == 1), "getprocs does not list init");
    Ok(())
}

fn float_math(seed: f64) -> f64 {
    let mut x = seed;
    let mut acc = 0.0f64;
    for i in 1..2000 {
        x = x * 1.000_001 + 1.0 / i as f64;
        acc += x / (1.0 + x * 0.25);
        if i % 100 == 0 {
            yield_now(); // let other FP users run on this hart
        }
    }
    acc
}

fn floating_point_survives_context_switches() -> TestResult {
    let expected: Vec<f64> = (0..4).map(|i| float_math(i as f64 + 0.5)).collect();
    let mut pids = Vec::new();
    for i in 0..4 {
        let pid = try_or!(fork(), "fork");
        if pid == 0 {
            let v = float_math(i as f64 + 0.5);
            exit(if v == expected[i] { 0 } else { 1 });
        }
        pids.push(pid);
    }
    let threads: Vec<_> = (0..3).map(|i| thread::spawn(move || float_math(i as f64 + 0.5)).unwrap()).collect();
    for (i, h) in threads.into_iter().enumerate() {
        ensure_eq!(try_or!(h.join(), "join"), expected[i], "thread {} computed a different result", i);
    }
    for _ in pids {
        let (_, st) = try_or!(wait(), "wait");
        ensure_eq!(st, 0, "a child computed a different floating point result");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// memory
// ---------------------------------------------------------------------------

fn sbrk_grow_and_use() -> TestResult {
    let old = try_or!(syscall::sbrk(0), "sbrk(0)");
    let p = try_or!(syscall::sbrk(64 * 1024), "sbrk(64K)");
    ensure_eq!(p, old, "sbrk returns the old break");
    let mem = unsafe { core::slice::from_raw_parts_mut(p as *mut u8, 64 * 1024) };
    for (i, b) in mem.iter_mut().enumerate() {
        *b = i as u8;
    }
    ensure!(mem.iter().enumerate().all(|(i, &b)| b == i as u8), "heap memory does not hold data");
    let now = try_or!(syscall::sbrk(0), "sbrk(0)");
    ensure_eq!(now, old + 64 * 1024, "new break");
    try_or!(syscall::sbrk(-64 * 1024), "shrink");
    ensure_eq!(try_or!(syscall::sbrk(0), "sbrk(0)"), old, "break after shrinking");
    Ok(())
}

fn sbrk_too_much() -> TestResult {
    match syscall::sbrk(1 << 40) {
        Err(_) => Ok(()),
        Ok(_) => Err("sbrk(1 TiB) should fail".into()),
    }
}

fn sbrk_shrunk_memory_is_gone() -> TestResult {
    let p = try_or!(syscall::sbrk(8192), "sbrk");
    unsafe { core::ptr::write_volatile(p as *mut u8, 1) };
    try_or!(syscall::sbrk(-8192), "shrink");
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        unsafe { core::ptr::write_volatile(p as *mut u8, 2) };
        exit(0);
    }
    let (_, st) = try_or!(wait(), "wait");
    ensure_eq!(st, abi::exit::SEGFAULT, "touching memory after shrinking the heap");
    Ok(())
}

fn heap_vec_and_string() -> TestResult {
    let mut v: Vec<String> = Vec::new();
    for i in 0..1000 {
        v.push(format!("item {}", i));
    }
    ensure_eq!(v[999], "item 999", "vector of strings");
    let total: usize = v.iter().map(|s| s.len()).sum();
    ensure!(total > 6000, "strings too short");
    Ok(())
}

fn bad_pointers_give_efault() -> TestResult {
    // The kernel must check user pointers instead of crashing.
    let r = syscall::write(1, unsafe { core::slice::from_raw_parts(0x10 as *const u8, 8) });
    ensure_eq!(r, Err(Errno::EFAULT), "write from a null pointer");
    let r = syscall::write(1, unsafe { core::slice::from_raw_parts(0x8000_0000 as *const u8, 8) });
    ensure_eq!(r, Err(Errno::EFAULT), "write from kernel memory");
    let r = syscall::read(0, unsafe { core::slice::from_raw_parts_mut(0x8000_0000 as *mut u8, 8) });
    ensure_eq!(r, Err(Errno::EFAULT), "read into kernel memory");
    let r = syscall::ret(syscall::syscall3(abi::nr::WAIT, usize::MAX, 0x8000_0000, 0));
    ensure!(r.is_err(), "wait with a kernel status pointer must fail");
    Ok(())
}

fn memstat_counts_frames() -> TestResult {
    let a = memstat();
    ensure!(a.total_frames > 1000, "total frames {}", a.total_frames);
    ensure!(a.free_frames > 0 && a.free_frames <= a.total_frames, "free frames");
    let p = try_or!(syscall::sbrk(40 * 4096), "sbrk");
    unsafe { core::ptr::write_bytes(p as *mut u8, 1, 40 * 4096) };
    let b = memstat();
    ensure!(b.proc_resident >= a.proc_resident + 40, "resident pages did not grow");
    Ok(())
}

// ---------------------------------------------------------------------------
// pipes
// ---------------------------------------------------------------------------

fn pipe_data_through_fork() -> TestResult {
    let (r, w) = try_or!(pipe(), "pipe");
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        drop(r);
        for i in 0..100u32 {
            let _ = w.write_all(&i.to_le_bytes());
        }
        exit(0);
    }
    drop(w);
    let data = try_or!(r.read_to_end(), "read");
    let _ = wait();
    ensure_eq!(data.len(), 400, "bytes received");
    for i in 0..100u32 {
        ensure_eq!(data[i as usize * 4..i as usize * 4 + 4], i.to_le_bytes(), "word {}", i);
    }
    Ok(())
}

fn pipe_large_transfer() -> TestResult {
    // Much more than the pipe buffer: the writer must block and resume.
    const N: usize = 200 * 1024;
    let (r, w) = try_or!(pipe(), "pipe");
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        drop(r);
        let chunk: Vec<u8> = (0..1000).map(|i| (i % 251) as u8).collect();
        let mut sent = 0;
        while sent < N {
            let n = (N - sent).min(chunk.len());
            if w.write_all(&chunk[..n]).is_err() {
                exit(1);
            }
            sent += n;
        }
        exit(0);
    }
    drop(w);
    let mut total = 0;
    let mut buf = vec![0u8; 3000];
    let mut pos = 0usize;
    loop {
        let n = try_or!(r.read(&mut buf), "read");
        if n == 0 {
            break;
        }
        for &b in &buf[..n] {
            ensure_eq!(b, ((pos % 1000) % 251) as u8, "byte {}", pos);
            pos += 1;
        }
        total += n;
    }
    let (_, st) = try_or!(wait(), "wait");
    ensure_eq!(st, 0, "writer status");
    ensure_eq!(total, N, "bytes received");
    Ok(())
}

fn pipe_eof_when_writer_closes() -> TestResult {
    let (r, w) = try_or!(pipe(), "pipe");
    try_or!(w.write_all(b"abc"), "write");
    drop(w);
    let mut buf = [0u8; 10];
    ensure_eq!(try_or!(r.read(&mut buf), "read"), 3, "first read");
    ensure_eq!(try_or!(r.read(&mut buf), "read"), 0, "read after writer closed (EOF)");
    Ok(())
}

fn pipe_broken() -> TestResult {
    let (r, w) = try_or!(pipe(), "pipe");
    drop(r);
    ensure_eq!(w.write(b"x"), Err(Errno::EPIPE), "write with no reader");
    Ok(())
}

fn pipe_blocks_reader() -> TestResult {
    let (r, w) = try_or!(pipe(), "pipe");
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        let _ = sleep_ms(50);
        let _ = w.write_all(b"late");
        exit(0);
    }
    drop(w);
    let t0 = time_us();
    let mut buf = [0u8; 8];
    let n = try_or!(r.read(&mut buf), "read");
    ensure!(time_us() - t0 >= 40_000, "read did not block until data arrived");
    ensure_eq!(&buf[..n], b"late", "data");
    let _ = wait();
    Ok(())
}

fn dup_shares_file() -> TestResult {
    let (r, w) = try_or!(pipe(), "pipe");
    let w2 = try_or!(fs::dup(w.fd()), "dup");
    drop(w);
    try_or!(syscall::write(w2, b"via dup"), "write via dup");
    try_or!(syscall::close(w2), "close");
    let s = try_or!(r.read_to_string(), "read");
    ensure_eq!(s, "via dup", "data");
    Ok(())
}

fn bad_fd() -> TestResult {
    ensure_eq!(syscall::write(77, b"x"), Err(Errno::EBADF), "write to fd 77");
    ensure_eq!(syscall::close(77), Err(Errno::EBADF), "close fd 77");
    ensure_eq!(syscall::write(100_000, b"x"), Err(Errno::EBADF), "write to a huge fd");
    Ok(())
}

// ---------------------------------------------------------------------------
// threads
// ---------------------------------------------------------------------------

fn thread_spawn_join() -> TestResult {
    let mut hs = Vec::new();
    for i in 0..4u64 {
        hs.push(try_or!(thread::spawn(move || i * 10), "spawn"));
    }
    for (i, h) in hs.into_iter().enumerate() {
        ensure_eq!(try_or!(h.join(), "join"), i as u64 * 10, "thread result");
    }
    Ok(())
}

static SHARED: AtomicU64 = AtomicU64::new(0);

fn threads_share_memory() -> TestResult {
    SHARED.store(0, Ordering::SeqCst);
    let hs: Vec<_> = (0..4)
        .map(|_| {
            thread::spawn(|| {
                for _ in 0..10_000 {
                    SHARED.fetch_add(1, Ordering::SeqCst);
                }
            })
            .unwrap()
        })
        .collect();
    for h in hs {
        try_or!(h.join(), "join");
    }
    ensure_eq!(SHARED.load(Ordering::SeqCst), 40_000, "atomic counter");
    Ok(())
}

fn threads_have_own_tids() -> TestResult {
    let me = gettid();
    let h = try_or!(thread::spawn(gettid), "spawn");
    let t = try_or!(h.join(), "join");
    ensure!(t != me, "new thread has the creator's tid");
    let pid = getpid();
    let h = try_or!(thread::spawn(getpid), "spawn");
    ensure_eq!(try_or!(h.join(), "join"), pid, "threads share the process id");
    Ok(())
}

static WORD: AtomicU32 = AtomicU32::new(0);

fn futex_wait_and_wake() -> TestResult {
    WORD.store(0, Ordering::SeqCst);
    let h = try_or!(
        thread::spawn(|| {
            while WORD.load(Ordering::SeqCst) == 0 {
                let _ = syscall::futex_wait(&WORD, 0);
            }
            WORD.load(Ordering::SeqCst)
        }),
        "spawn"
    );
    let _ = sleep_ms(30);
    WORD.store(7, Ordering::SeqCst);
    try_or!(syscall::futex_wake(&WORD, 1), "wake");
    ensure_eq!(try_or!(h.join(), "join"), 7, "waiter saw the new value");
    Ok(())
}

fn futex_value_mismatch() -> TestResult {
    WORD.store(5, Ordering::SeqCst);
    ensure_eq!(syscall::futex_wait(&WORD, 4), Err(Errno::EAGAIN), "wait with a stale value must not sleep");
    Ok(())
}

fn exit_kills_all_threads() -> TestResult {
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        for _ in 0..3 {
            // (yield: the base scheduler, FIFO, never preempts a spinning
            // thread, so without it the exiting thread might never run)
            let _ = thread::spawn(|| loop {
                yield_now();
            });
        }
        let _ = sleep_ms(20);
        exit(3);
    }
    let (_, st) = try_or!(wait(), "wait");
    ensure_eq!(st, 3, "status of a multi-threaded process");
    Ok(())
}

fn thread_join_twice() -> TestResult {
    let h = try_or!(thread::spawn(|| 1), "spawn");
    let tid = h.tid();
    try_or!(h.join(), "join");
    let r = syscall::ret(syscall::syscall1(abi::nr::THREAD_JOIN, tid));
    ensure!(r.is_err(), "joining a thread twice must fail");
    Ok(())
}

// ---------------------------------------------------------------------------
// files (need the disk)
// ---------------------------------------------------------------------------

fn file_write_read() -> TestResult {
    let data: Vec<u8> = (0..10_000).map(|i| (i * 7) as u8).collect();
    try_or!(fs::write_file("/tmp/ut_wr", &data), "write");
    let back = try_or!(fs::read("/tmp/ut_wr"), "read");
    ensure_eq!(back.len(), data.len(), "size");
    ensure!(back == data, "file contents differ");
    try_or!(fs::unlink("/tmp/ut_wr"), "unlink");
    Ok(())
}

fn file_open_errors() -> TestResult {
    ensure_eq!(File::open_read("/no/such/file").err(), Some(Errno::ENOENT), "open of a missing file");
    ensure_eq!(File::open("/", abi::open::O_WRONLY).err(), Some(Errno::EISDIR), "opening a directory for writing");
    Ok(())
}

fn file_truncate_and_append() -> TestResult {
    try_or!(fs::write_file("/tmp/ut_ta", b"hello world"), "write");
    try_or!(fs::write_file("/tmp/ut_ta", b"bye"), "rewrite (O_TRUNC)");
    ensure_eq!(try_or!(fs::read_to_string("/tmp/ut_ta"), "read"), "bye", "truncate");
    {
        let f = try_or!(File::open("/tmp/ut_ta", abi::open::O_WRONLY | abi::open::O_APPEND), "open append");
        try_or!(f.write_all(b"!!"), "append");
    }
    ensure_eq!(try_or!(fs::read_to_string("/tmp/ut_ta"), "read"), "bye!!", "append");
    try_or!(fs::unlink("/tmp/ut_ta"), "unlink");
    Ok(())
}

fn directories() -> TestResult {
    try_or!(fs::mkdir("/tmp/ut_d"), "mkdir");
    ensure_eq!(fs::mkdir("/tmp/ut_d").err(), Some(Errno::EEXIST), "mkdir twice");
    try_or!(fs::write_file("/tmp/ut_d/a", b"1"), "create a");
    try_or!(fs::write_file("/tmp/ut_d/b", b"22"), "create b");
    let names: Vec<String> = try_or!(fs::read_dir("/tmp/ut_d"), "read_dir").iter().map(|e| e.name().to_string()).collect();
    for n in [".", "..", "a", "b"] {
        ensure!(names.iter().any(|x| x == n), "'{}' missing from listing {:?}", n, names);
    }
    ensure_eq!(fs::unlink("/tmp/ut_d").err(), Some(Errno::ENOTEMPTY), "unlink of a non-empty directory");
    try_or!(fs::unlink("/tmp/ut_d/a"), "unlink a");
    try_or!(fs::unlink("/tmp/ut_d/b"), "unlink b");
    try_or!(fs::unlink("/tmp/ut_d"), "unlink dir");
    ensure!(!fs::exists("/tmp/ut_d"), "directory still exists");
    Ok(())
}

fn chdir_and_relative_paths() -> TestResult {
    try_or!(fs::mkdir("/tmp/ut_cd"), "mkdir");
    try_or!(fs::chdir("/tmp/ut_cd"), "chdir");
    ensure_eq!(try_or!(fs::getcwd(), "getcwd"), "/tmp/ut_cd", "cwd");
    try_or!(fs::write_file("rel", b"relative"), "create relative");
    ensure_eq!(try_or!(fs::read_to_string("/tmp/ut_cd/rel"), "read absolute"), "relative", "contents");
    try_or!(fs::chdir(".."), "chdir ..");
    ensure_eq!(try_or!(fs::getcwd(), "getcwd"), "/tmp", "cwd after ..");
    try_or!(fs::unlink("ut_cd/rel"), "unlink");
    try_or!(fs::unlink("ut_cd"), "unlink dir");
    try_or!(fs::chdir("/"), "chdir /");
    ensure_eq!(fs::chdir("/bin/sh").err(), Some(Errno::ENOTDIR), "chdir into a file");
    Ok(())
}

fn hard_links() -> TestResult {
    try_or!(fs::write_file("/tmp/ut_l1", b"shared"), "create");
    try_or!(fs::link("/tmp/ut_l1", "/tmp/ut_l2"), "link");
    ensure_eq!(try_or!(fs::stat("/tmp/ut_l1"), "stat").nlink, 2, "nlink after link");
    try_or!(fs::unlink("/tmp/ut_l1"), "unlink original");
    ensure_eq!(try_or!(fs::read_to_string("/tmp/ut_l2"), "read link"), "shared", "data via the second name");
    ensure_eq!(try_or!(fs::stat("/tmp/ut_l2"), "stat").nlink, 1, "nlink after unlink");
    try_or!(fs::unlink("/tmp/ut_l2"), "unlink");
    Ok(())
}

fn unlink_open_file() -> TestResult {
    // An unlinked file lives on while it is open (Unix semantics).
    try_or!(fs::write_file("/tmp/ut_uo", b"still here"), "create");
    let f = try_or!(File::open_read("/tmp/ut_uo"), "open");
    try_or!(fs::unlink("/tmp/ut_uo"), "unlink");
    ensure!(!fs::exists("/tmp/ut_uo"), "name still exists");
    ensure_eq!(try_or!(f.read_to_string(), "read"), "still here", "data of the unlinked file");
    Ok(())
}

fn fstat_sizes_and_types() -> TestResult {
    try_or!(fs::write_file("/tmp/ut_st", &[0u8; 1234]), "create");
    let st = try_or!(fs::stat("/tmp/ut_st"), "stat");
    ensure_eq!(st.size, 1234, "size");
    ensure_eq!(st.file_type(), abi::FileType::File, "type");
    let st = try_or!(fs::stat("/"), "stat /");
    ensure_eq!(st.file_type(), abi::FileType::Dir, "type of /");
    try_or!(fs::unlink("/tmp/ut_st"), "unlink");
    Ok(())
}

fn exec_echo() -> TestResult {
    let (r, w) = try_or!(pipe(), "pipe");
    let pid = try_or!(fork(), "fork");
    if pid == 0 {
        let _ = fs::dup2(w.fd(), 1);
        drop(w);
        drop(r);
        let e = exec("/bin/echo", &["echo", "hello", "exec"]);
        eprintln!("exec failed: {}", e);
        exit(127);
    }
    drop(w);
    let out = try_or!(r.read_to_string(), "read");
    let (_, st) = try_or!(wait(), "wait");
    ensure_eq!(st, 0, "echo status");
    ensure_eq!(out, "hello exec\n", "echo output");
    Ok(())
}

fn exec_bad_files() -> TestResult {
    ensure_eq!(exec("/no/such/program", &["x"]), Errno::ENOENT, "exec of a missing file");
    try_or!(fs::write_file("/tmp/ut_notelf", b"#!/bin/sh\necho hi\n"), "create");
    ensure_eq!(exec("/tmp/ut_notelf", &["x"]), Errno::ENOEXEC, "exec of a non-ELF file");
    try_or!(fs::unlink("/tmp/ut_notelf"), "unlink");
    Ok(())
}

fn many_files_open() -> TestResult {
    let mut v = Vec::new();
    loop {
        match File::open_read("/README") {
            Ok(f) => v.push(f),
            Err(Errno::EMFILE) => break,
            Err(e) => return Err(format!("unexpected error {:?}", e)),
        }
        if v.len() > 100 {
            return Err("no per-process file limit".into());
        }
    }
    ensure!(v.len() >= 20, "only {} files could be opened", v.len());
    Ok(())
}

fn concurrent_file_writers() -> TestResult {
    // Several processes create, write and read back their own files.
    for i in 0..4 {
        if try_or!(fork(), "fork") == 0 {
            let name = format!("/tmp/ut_cw{}", i);
            let data = vec![b'a' + i as u8; 5000];
            for _ in 0..5 {
                if fs::write_file(&name, &data).is_err() {
                    exit(1);
                }
                match fs::read(&name) {
                    Ok(d) if d == data => {}
                    _ => exit(2),
                }
            }
            let _ = fs::unlink(&name);
            exit(0);
        }
    }
    for _ in 0..4 {
        let (_, st) = try_or!(wait(), "wait");
        ensure_eq!(st, 0, "writer status");
    }
    Ok(())
}

#[no_mangle]
pub fn main(args: &[&str]) -> i32 {
    test::run(
        "usertests",
        tests![
            fork_wait,
            fork_many,
            wait_without_children,
            waitpid_specific,
            waitpid_nohang,
            pids_and_parents,
            fork_memory_isolation,
            kill_child,
            kill_sleeping_child,
            kill_nonexistent,
            segfault_kills_child,
            kernel_memory_protected,
            stack_overflow_segfaults,
            exit_status_values,
            orphans_are_reaped,
            fork_until_limit,
            sleep_duration,
            clock_monotonic,
            yield_returns,
            nice_roundtrip,
            getprocs_lists_me,
            floating_point_survives_context_switches,
            sbrk_grow_and_use,
            sbrk_too_much,
            sbrk_shrunk_memory_is_gone,
            heap_vec_and_string,
            bad_pointers_give_efault,
            memstat_counts_frames,
            pipe_data_through_fork,
            pipe_large_transfer,
            pipe_eof_when_writer_closes,
            pipe_broken,
            pipe_blocks_reader,
            dup_shares_file,
            bad_fd,
            thread_spawn_join,
            threads_share_memory,
            threads_have_own_tids,
            futex_wait_and_wake,
            futex_value_mismatch,
            exit_kills_all_threads,
            thread_join_twice,
            file_write_read,
            file_open_errors,
            file_truncate_and_append,
            directories,
            chdir_and_relative_paths,
            hard_links,
            unlink_open_file,
            fstat_sizes_and_types,
            exec_echo,
            exec_bad_files,
            many_files_open,
            concurrent_file_writers,
        ],
        &args[1..],
    )
}
