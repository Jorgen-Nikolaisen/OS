//! Processes: a resource container (address space, open files, current
//! directory) shared by one or more threads.
//!
//! Following Linux, a process's pid is the tid of its first thread. The
//! process tree (parent/children), thread lists and exit status are
//! protected by one global spinlock, `WAIT_LOCK` (xv6 calls it `wait_lock`).
//!
//! Lifecycle of a process:
//! 1. `fork` copies the caller's address space and file table into a new
//!    process with one thread.
//! 2. `exit` (or the last thread calling `thread_exit`) tears down open files
//!    and marks the process a *zombie*; its children are handed to init.
//! 3. The parent's `wait` reaps the zombie: frees its thread slots, and with
//!    the last reference the address space.

pub mod elf;
pub mod exec;
pub mod futex;

use crate::fs::file::FdTable;
use crate::mm::uvm::AddressSpace;
use crate::sync::{Once, SleepLock, SpinLock, SpinLockGuard};
use crate::task::{self, Task, TaskState};
use abi::Errno;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicUsize, Ordering};

/// Protects every process's `Relations`.
pub static WAIT_LOCK: SpinLock<()> = SpinLock::new("wait", ());

/// The first process (pid 1); adopts orphans.
static INIT: Once<Arc<Process>> = Once::new();

pub struct Relations {
    pub parent: Weak<Process>,
    pub children: Vec<Arc<Process>>,
    /// Task slots of all threads not yet reaped (live and zombie).
    pub threads: Vec<usize>,
    pub live_threads: usize,
    /// `exit` was called: the other threads are being killed.
    pub exiting: bool,
    pub zombie: bool,
    pub exit_status: i32,
}

pub struct Process {
    pub pid: usize,
    /// The address space (shared by all threads).
    pub mm: SleepLock<AddressSpace>,
    satp: AtomicUsize,
    pub files: SpinLock<FdTable>,
    /// Inode number of the current directory.
    pub cwd: SpinLock<u32>,
    ppid: AtomicUsize,
    rel: UnsafeCell<Relations>,
}

unsafe impl Sync for Process {}
unsafe impl Send for Process {}

impl Process {
    fn new(pid: usize, mm: AddressSpace, files: FdTable, cwd: u32, parent: Option<&Arc<Process>>) -> Process {
        let satp = mm.satp();
        Process {
            pid,
            mm: SleepLock::new("mm", mm),
            satp: AtomicUsize::new(satp),
            files: SpinLock::new("fdtable", files),
            cwd: SpinLock::new("cwd", cwd),
            ppid: AtomicUsize::new(parent.map(|p| p.pid).unwrap_or(0)),
            rel: UnsafeCell::new(Relations {
                parent: parent.map(Arc::downgrade).unwrap_or_default(),
                children: Vec::new(),
                threads: Vec::new(),
                live_threads: 0,
                exiting: false,
                zombie: false,
                exit_status: 0,
            }),
        }
    }

    /// The process tree fields; requires WAIT_LOCK (proved by the guard).
    #[allow(clippy::mut_from_ref)]
    pub fn rel<'a>(&'a self, _g: &'a SpinLockGuard<'_, ()>) -> &'a mut Relations {
        unsafe { &mut *self.rel.get() }
    }

    pub fn satp(&self) -> usize {
        self.satp.load(Ordering::Acquire)
    }

    pub fn ppid(&self) -> usize {
        self.ppid.load(Ordering::Relaxed)
    }

    /// Resident user pages (best effort, for `ps`).
    pub fn resident_pages(&self) -> usize {
        self.mm.try_lock().map(|m| m.resident).unwrap_or(0)
    }

    /// Replace the address space (exec). The old one is returned so the
    /// caller can drop it after switching this hart to the kernel page table.
    pub fn replace_mm(&self, new: AddressSpace) -> AddressSpace {
        let mut mm = self.mm.lock();
        self.satp.store(new.satp(), Ordering::Release);
        core::mem::replace(&mut *mm, new)
    }

    /// Look up a file descriptor.
    pub fn file(&self, fd: usize) -> Result<Arc<crate::fs::file::File>, Errno> {
        self.files.lock().get(fd)
    }
}

/// Create the first process. Its thread starts in the kernel at `f` (which
/// typically mounts the file system and then execs `/init`).
pub fn spawn_init(f: fn(usize)) {
    let t = task::alloc("init").expect("no task slot for init");
    let mm = AddressSpace::new().expect("no memory for init");
    let p = Arc::new(Process::new(t.tid(), mm, FdTable::new(), crate::fs::ROOT_INUM, None));
    {
        let g = WAIT_LOCK.lock();
        let r = p.rel(&g);
        r.threads.push(t.slot());
        r.live_threads = 1;
    }
    unsafe {
        t.data().process = Some(p.clone());
        t.data().kernel_fn = Some((f, 0));
    }
    INIT.set(p);
    task::start(t, 0);
}

/// Find a live (non-zombie) process by pid.
pub fn find(pid: usize) -> Option<Arc<Process>> {
    let t = task::by_tid(pid)?;
    let p = t.process()?.clone();
    if p.pid == pid {
        Some(p)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// fork
// ---------------------------------------------------------------------------

/// Duplicate the calling process. Returns the child's pid (in the parent);
/// the child returns 0 from the same system call.
pub fn fork() -> Result<usize, Errno> {
    let parent = task::current_process();
    let me = task::current();
    let t = task::alloc(me.name()).ok_or(Errno::EAGAIN)?;

    let child_mm = match parent.mm.lock().fork_copy() {
        Ok(m) => m,
        Err(e) => {
            task::abandon(t);
            return Err(e);
        }
    };
    let files = parent.files.lock().clone();
    let cwd = *parent.cwd.lock();
    crate::fs::retain_inode(cwd);
    let child = Arc::new(Process::new(t.tid(), child_mm, files, cwd, Some(&parent)));

    // The child resumes from the same trap frame, but sees 0 as the result.
    *t.trapframe() = *me.trapframe();
    t.trapframe().regs[10] = 0;
    unsafe { t.data().process = Some(child.clone()) };

    {
        let g = WAIT_LOCK.lock();
        let r = child.rel(&g);
        r.threads.push(t.slot());
        r.live_threads = 1;
        parent.rel(&g).children.push(child.clone());
    }
    task::start(t, task::nice_of(me));
    Ok(child.pid)
}

// ---------------------------------------------------------------------------
// exit
// ---------------------------------------------------------------------------

/// `exit(status)`: end the whole process.
pub fn exit_process(status: i32) -> ! {
    // (A block, so that `p` is dropped before exit_thread, which never
    // returns: a reference kept on this stack would never be released and
    // the process - with all its memory - would never be freed.)
    {
        let p = task::current_process();
        let me = task::current().slot();
        let g = WAIT_LOCK.lock();
        let r = p.rel(&g);
        if !r.exiting {
            r.exiting = true;
            r.exit_status = status;
        }
        // Kill the other threads; each exits when it next enters the kernel
        // or wakes up.
        for &slot in r.threads.iter() {
            if slot != me {
                task::kill(task::task(slot));
            }
        }
    }
    exit_thread(status)
}

/// The current thread was killed (kill(), or a fatal fault): exit with the
/// status recorded by `kill_current` (or 137).
pub fn exit_killed() -> ! {
    let status = {
        let p = task::current_process();
        let g = WAIT_LOCK.lock();
        let r = p.rel(&g);
        if r.exiting {
            r.exit_status
        } else {
            abi::exit::KILLED
        }
    };
    exit_process(status)
}

/// Mark the current process as killed with exit status `status`.
pub fn kill_current(status: i32) {
    let p = task::current_process();
    let g = WAIT_LOCK.lock();
    let r = p.rel(&g);
    if !r.exiting {
        r.exiting = true;
        r.exit_status = status;
    }
    for &slot in r.threads.iter() {
        task::kill(task::task(slot));
    }
}

/// End the calling thread. If it is the last one, the process dies.
pub fn exit_thread(code: i32) -> ! {
    let p = task::current_process();
    let me = task::current();
    if let Some(init) = INIT.get() {
        if Arc::ptr_eq(init, &p) {
            panic!("init exited (status {})", code);
        }
    }
    {
        let mut mm = p.mm.lock();
        mm.threads = mm.threads.saturating_sub(1);
    }
    let last = {
        let g = WAIT_LOCK.lock();
        let r = p.rel(&g);
        r.live_threads -= 1;
        r.live_threads == 0
    };

    if !last {
        // Wake a thread_join()er, who reaps us.
        let g = WAIT_LOCK.lock();
        drop(p);
        task::exit_current(code, g, me as *const Task as usize);
    }

    // Last thread: release resources (closing files may sleep, so this
    // happens before we take the spinlock).
    let files = p.files.lock().take_all();
    drop(files);
    let cwd = *p.cwd.lock();
    crate::fs::release_inode(cwd);

    let g = WAIT_LOCK.lock();
    let r = p.rel(&g);
    if !r.exiting {
        r.exit_status = code;
    }
    r.zombie = true;
    // Give our children to init.
    let orphans = core::mem::take(&mut r.children);
    let init = INIT.get().expect("no init process").clone();
    let mut init_has_zombie = false;
    for c in orphans {
        let cr = c.rel(&g);
        cr.parent = Arc::downgrade(&init);
        c.ppid.store(init.pid, Ordering::Relaxed);
        init_has_zombie |= cr.zombie;
        init.rel(&g).children.push(c);
    }
    if init_has_zombie {
        task::wakeup(Arc::as_ptr(&init) as usize);
    }
    let parent_chan = r.parent.upgrade().map(|pp| Arc::as_ptr(&pp) as usize).unwrap_or(0);
    drop(p);
    task::exit_current(code, g, parent_chan)
}

// ---------------------------------------------------------------------------
// wait
// ---------------------------------------------------------------------------

/// Wait for a child (`pid` = -1 for any) to exit. Returns (pid, status), or
/// (0, 0) with WNOHANG if no child has exited yet.
pub fn wait(pid: isize, options: usize) -> Result<(usize, i32), Errno> {
    let me = task::current_process();
    let mut g = WAIT_LOCK.lock();
    loop {
        let r = me.rel(&g);
        if r.children.is_empty() || (pid > 0 && !r.children.iter().any(|c| c.pid == pid as usize)) {
            return Err(Errno::ECHILD);
        }
        let found = r.children.iter().position(|c| (pid <= 0 || c.pid == pid as usize) && c.rel(&g).zombie);
        if let Some(i) = found {
            let child = r.children.remove(i);
            let cr = child.rel(&g);
            let status = cr.exit_status;
            let slots = core::mem::take(&mut cr.threads);
            drop(g);
            for slot in slots {
                task::reap(task::task(slot));
            }
            let cpid = child.pid;
            debug_assert_eq!(Arc::strong_count(&child), 1, "someone still holds process {}", cpid);
            drop(child); // last reference: frees the address space
            return Ok((cpid, status));
        }
        if options & abi::wait::WNOHANG != 0 {
            return Ok((0, 0));
        }
        if task::current_killed() {
            return Err(Errno::EINTR);
        }
        g = task::sleep(Arc::as_ptr(&me) as usize, g);
    }
}

// ---------------------------------------------------------------------------
// kill
// ---------------------------------------------------------------------------

pub fn kill(pid: usize) -> Result<(), Errno> {
    let p = find(pid).ok_or(Errno::ESRCH)?;
    let g = WAIT_LOCK.lock();
    let r = p.rel(&g);
    if r.zombie {
        return Err(Errno::ESRCH);
    }
    if !r.exiting {
        r.exiting = true;
        r.exit_status = abi::exit::KILLED;
    }
    for &slot in r.threads.iter() {
        task::kill(task::task(slot));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Threads
// ---------------------------------------------------------------------------

/// Start a new thread in the calling process at `entry(arg)` with the user
/// stack pointer `stack_top`. Returns its tid.
pub fn thread_create(entry: usize, arg: usize, stack_top: usize) -> Result<usize, Errno> {
    if !crate::mm::layout::is_user_addr(entry) || !crate::mm::layout::is_user_addr(stack_top - 1) {
        return Err(Errno::EINVAL);
    }
    let p = task::current_process();
    let me = task::current();
    let t = task::alloc(me.name()).ok_or(Errno::EAGAIN)?;
    let tf = t.trapframe();
    *tf = crate::trap::TrapFrame::zero();
    tf.sepc = entry;
    tf.regs[2] = stack_top & !0xf; // sp
    tf.regs[3] = me.trapframe().regs[3]; // gp
    tf.regs[10] = arg; // a0
    unsafe { t.data().process = Some(p.clone()) };
    p.mm.lock().threads += 1;
    {
        let g = WAIT_LOCK.lock();
        let r = p.rel(&g);
        if r.exiting {
            drop(g);
            p.mm.lock().threads -= 1;
            task::abandon(t);
            return Err(Errno::ESRCH);
        }
        r.threads.push(t.slot());
        r.live_threads += 1;
    }
    task::start(t, task::nice_of(me));
    Ok(t.tid())
}

/// Wait for thread `tid` of the calling process to exit; returns its code.
pub fn thread_join(tid: usize) -> Result<i32, Errno> {
    let p = task::current_process();
    let me = task::current();
    if tid == me.tid() {
        return Err(Errno::EDEADLK);
    }
    let mut g = WAIT_LOCK.lock();
    loop {
        let r = p.rel(&g);
        let idx = r
            .threads
            .iter()
            .position(|&s| task::task(s).tid() == tid)
            .ok_or(Errno::ESRCH)?;
        let t = task::task(r.threads[idx]);
        if task::state_of(t) == TaskState::Zombie {
            r.threads.remove(idx);
            drop(g);
            return Ok(task::reap(t));
        }
        if task::current_killed() {
            return Err(Errno::EINTR);
        }
        g = task::sleep(t as *const Task as usize, g);
    }
}
