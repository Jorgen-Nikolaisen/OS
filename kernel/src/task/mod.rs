//! Threads ("tasks") and the glue between the kernel and the scheduling
//! policy (`labs/sched`).
//!
//! Every thread - user or kernel - is a `Task` in the fixed table `TASKS`.
//! Its slot index is the `TaskId` the policy sees. Each slot owns a kernel
//! stack (mapped at boot, see `mm::layout`) whose top holds the thread's
//! `TrapFrame`.
//!
//! ## States
//!
//! ```text
//!   Unused -> Embryo -> Runnable <-> Running -> Zombie -> Unused
//!                          ^            |
//!                          +- Sleeping -+
//! ```
//!
//! ## Locking
//!
//! One global spinlock, `SCHED`, protects every task's `SchedInfo` (state,
//! wait channel, statistics) *and* the policy object. A thread that gives up
//! the CPU acquires `SCHED`, updates its state, and switches to its hart's
//! scheduler loop while still holding the lock; the scheduler loop (or the
//! next thread) releases it. Holding the lock across the switch is what makes
//! "change state + switch" atomic: no other hart can pick this thread before
//! its registers are saved.

pub mod context;
pub mod switch;

use crate::cpu::{cpu, cpuid, mycpu, pop_off, push_off, MAX_CPUS, NO_TASK};
use crate::mm::layout::kstack_top;
use crate::proc::Process;
use crate::riscv::{intr_get, intr_off, intr_on, wfi};
use crate::sync::{RawSpinLock, SpinLockGuard};
use crate::timer::now_us;
use crate::trap::TrapFrame;
use crate::{print, println};
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use context::Context;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use sched::{Enqueue, Scheduler, Stop, TaskInfo};
use switch::context_switch;

/// Maximum number of threads in the system.
pub const NTASK: usize = sched::MAX_TASKS;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TaskState {
    Unused,
    Embryo,
    Runnable,
    Running,
    Sleeping,
    Zombie,
}

/// Scheduling state of a thread. Protected by `SCHED`.
pub struct SchedInfo {
    pub state: TaskState,
    pub tid: usize,
    /// What we are sleeping on (an address), 0 if not sleeping.
    pub chan: usize,
    pub nice: i32,
    /// CPU running the thread (when Running) or the CPU it last ran on.
    pub cpu: usize,
    pub created_us: u64,
    pub last_change_us: u64,
    pub ticks: u64,
    pub stats: abi::TaskStats,
}

impl SchedInfo {
    const fn new() -> SchedInfo {
        SchedInfo {
            state: TaskState::Unused,
            tid: 0,
            chan: 0,
            nice: 0,
            cpu: 0,
            created_us: 0,
            last_change_us: 0,
            ticks: 0,
            stats: abi::TaskStats { run_us: 0, wait_us: 0, dispatches: 0, preemptions: 0, first_run_us: 0 },
        }
    }
}

/// Data owned by the thread itself. Only the thread touches it while it is
/// alive; its creator before it first runs; its reaper after it died.
pub struct TaskData {
    pub context: Context,
    /// The process this thread belongs to (None for pure kernel threads).
    pub process: Option<Arc<Process>>,
    pub name: [u8; 16],
    /// Entry point for kernel threads.
    pub kernel_fn: Option<(fn(usize), usize)>,
    /// Thread exit code (for thread_join).
    pub exit_code: i32,
}

pub struct Task {
    sched: UnsafeCell<SchedInfo>,
    data: UnsafeCell<TaskData>,
    killed: AtomicBool,
    tid: AtomicUsize,
}

unsafe impl Sync for Task {}

impl Task {
    const fn new() -> Task {
        Task {
            sched: UnsafeCell::new(SchedInfo::new()),
            data: UnsafeCell::new(TaskData {
                context: Context::zero(),
                process: None,
                name: [0; 16],
                kernel_fn: None,
                exit_code: 0,
            }),
            killed: AtomicBool::new(false),
            tid: AtomicUsize::new(0),
        }
    }

    pub fn slot(&self) -> usize {
        (self as *const Task as usize - TASKS.as_ptr() as usize) / core::mem::size_of::<Task>()
    }

    /// Scheduling info. Caller must hold SCHED.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn si(&self) -> &mut SchedInfo {
        &mut *self.sched.get()
    }

    /// Thread-private data. See `TaskData` for who may access it.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn data(&self) -> &mut TaskData {
        &mut *self.data.get()
    }

    pub fn tid(&self) -> usize {
        self.tid.load(Ordering::Relaxed)
    }

    pub fn is_killed(&self) -> bool {
        self.killed.load(Ordering::Relaxed)
    }

    /// The thread's trap frame (top of its kernel stack).
    pub fn trapframe(&self) -> &'static mut TrapFrame {
        unsafe { &mut *(self.kstack_sp() as *mut TrapFrame) }
    }

    /// Initial kernel stack pointer: just below the trap frame.
    pub fn kstack_sp(&self) -> usize {
        (kstack_top(self.slot()) - core::mem::size_of::<TrapFrame>()) & !0xf
    }

    pub fn process(&self) -> Option<&Arc<Process>> {
        unsafe { self.data().process.as_ref() }
    }

    pub fn name(&self) -> &str {
        let n = unsafe { &self.data().name };
        let len = n.iter().position(|&b| b == 0).unwrap_or(16);
        core::str::from_utf8(&n[..len]).unwrap_or("?")
    }

    pub fn set_name(&self, name: &str) {
        let d = unsafe { self.data() };
        d.name = [0; 16];
        let b = name.as_bytes();
        let n = b.len().min(15);
        d.name[..n].copy_from_slice(&b[..n]);
    }
}

static TASKS: [Task; NTASK] = [const { Task::new() }; NTASK];

pub fn task(slot: usize) -> &'static Task {
    &TASKS[slot]
}

/// The scheduler lock (see module docs).
static SCHED: RawSpinLock = RawSpinLock::new("sched");

struct PolicyCell(UnsafeCell<Option<Box<dyn Scheduler>>>);
unsafe impl Sync for PolicyCell {}
static POLICY: PolicyCell = PolicyCell(UnsafeCell::new(None));
static POLICY_NAME: crate::sync::Once<&'static str> = crate::sync::Once::new();

/// The active policy. Caller must hold SCHED.
fn policy() -> &'static mut dyn Scheduler {
    debug_assert!(SCHED.holding());
    unsafe { (*POLICY.0.get()).as_deref_mut().expect("no scheduling policy installed") }
}

static NEXT_TID: AtomicUsize = AtomicUsize::new(1);

/// Install the scheduling policy called `name` (boot option `sched=`).
pub fn init(name: &str, ncpus: usize) {
    let p = match sched::by_name(name, ncpus) {
        Some(p) => p,
        None => panic!("unknown scheduler '{}'; choose one of {:?}", name, sched::POLICIES),
    };
    POLICY_NAME.set(p.name());
    unsafe { *POLICY.0.get() = Some(p) };
}

pub fn policy_name() -> &'static str {
    POLICY_NAME.get().copied().unwrap_or("?")
}

/// Change state, accounting the time spent in the old one.
fn set_state(si: &mut SchedInfo, new: TaskState, now: u64) {
    let dt = now.saturating_sub(si.last_change_us);
    match si.state {
        TaskState::Running => si.stats.run_us += dt,
        TaskState::Runnable => si.stats.wait_us += dt,
        _ => {}
    }
    si.state = new;
    si.last_change_us = now;
}

// ---------------------------------------------------------------------------
// Creating threads
// ---------------------------------------------------------------------------

/// Allocate a task slot (state Embryo). The caller fills in `data()` and then
/// calls `start`.
pub fn alloc(name: &str) -> Option<&'static Task> {
    let tid = NEXT_TID.fetch_add(1, Ordering::Relaxed);
    let now = now_us();
    SCHED.acquire();
    let mut found = None;
    for t in TASKS.iter() {
        let si = unsafe { t.si() };
        if si.state == TaskState::Unused {
            *si = SchedInfo::new();
            si.state = TaskState::Embryo;
            si.tid = tid;
            si.created_us = now;
            si.last_change_us = now;
            si.cpu = cpuid();
            t.tid.store(tid, Ordering::Relaxed);
            t.killed.store(false, Ordering::Relaxed);
            found = Some(t);
            break;
        }
    }
    SCHED.release();
    let t = found?;
    let d = unsafe { t.data() };
    d.context = Context::zero();
    d.context.ra = task_entry as *const () as usize;
    d.context.sp = t.kstack_sp();
    d.process = None;
    d.kernel_fn = None;
    d.exit_code = 0;
    t.set_name(name);
    Some(t)
}

/// Give an Embryo to the scheduler.
pub fn start(t: &Task, nice: i32) {
    let now = now_us();
    SCHED.acquire();
    let si = unsafe { t.si() };
    assert_eq!(si.state, TaskState::Embryo, "start: task is not an embryo");
    si.nice = nice;
    set_state(si, TaskState::Runnable, now);
    let info = TaskInfo { reason: Enqueue::New, nice, cpu: cpuid() };
    policy().enqueue(t.slot(), info, now);
    SCHED.release();
    kick_idle();
}

/// Give back an Embryo that will never run (creation failed half-way).
pub fn abandon(t: &Task) {
    let process = unsafe { t.data().process.take() };
    SCHED.acquire();
    let si = unsafe { t.si() };
    assert_eq!(si.state, TaskState::Embryo);
    si.state = TaskState::Unused;
    t.tid.store(0, Ordering::Relaxed);
    SCHED.release();
    drop(process);
}

/// Start a kernel thread running `f(arg)`. Returns its tid.
pub fn spawn_kernel_thread(name: &str, f: fn(usize), arg: usize) -> Option<usize> {
    let t = alloc(name)?;
    unsafe { t.data().kernel_fn = Some((f, arg)) };
    start(t, 0);
    Some(t.tid())
}

/// Every new thread starts here (its context's `ra`), on its kernel stack,
/// still holding SCHED from the scheduler loop.
extern "C" fn task_entry() -> ! {
    SCHED.release();
    let t = current();
    if let Some((f, arg)) = unsafe { t.data().kernel_fn } {
        intr_on();
        f(arg);
        exit_kernel_thread();
    }
    // A user thread (forked child or new thread): enter user mode.
    crate::trap::user_trap_return()
}

// ---------------------------------------------------------------------------
// Who am I?
// ---------------------------------------------------------------------------

/// Slot of the running thread, or NO_TASK.
pub fn current_slot() -> usize {
    push_off();
    let s = mycpu().current();
    pop_off();
    s
}

pub fn try_current() -> Option<&'static Task> {
    match current_slot() {
        NO_TASK => None,
        s => Some(&TASKS[s]),
    }
}

pub fn current() -> &'static Task {
    try_current().expect("current(): no thread is running on this CPU")
}

pub fn current_tid() -> usize {
    try_current().map(|t| t.tid()).unwrap_or(0)
}

/// For the panic handler: no locks, no checks.
pub fn current_tid_nolock() -> usize {
    let s = crate::cpu::cpu(crate::riscv::r_tp() % MAX_CPUS).current();
    if s < NTASK {
        TASKS[s].tid()
    } else {
        0
    }
}

pub fn current_killed() -> bool {
    try_current().map(|t| t.is_killed()).unwrap_or(false)
}

pub fn current_name() -> &'static str {
    match try_current() {
        Some(t) => t.name(),
        None => "kernel",
    }
}

pub fn current_process() -> Arc<Process> {
    current().process().expect("current thread has no process").clone()
}

/// The running thread's trap frame and the kernel stack pointer to use on
/// its next trap.
pub fn current_trapframe() -> (&'static mut TrapFrame, usize) {
    let t = current();
    (t.trapframe(), t.kstack_sp())
}

/// satp of the running thread's address space.
pub fn current_satp() -> usize {
    match current().process() {
        Some(p) => p.satp(),
        None => crate::mm::kvm::kernel_satp(),
    }
}

// ---------------------------------------------------------------------------
// Giving up the CPU
// ---------------------------------------------------------------------------

/// Switch from the current thread to this hart's scheduler loop. The caller
/// holds SCHED (and no other spinlock) and has already changed the state.
fn sched(t: &Task) {
    let c = mycpu();
    if !SCHED.holding() {
        panic!("sched: SCHED not held");
    }
    if c.noff() != 1 {
        panic!(
            "sched: thread {} tried to sleep or yield while holding {} spinlock(s); \
             that would deadlock",
            t.tid(),
            c.noff() - 1
        );
    }
    if unsafe { t.si().state } == TaskState::Running {
        panic!("sched: thread is still Running");
    }
    if intr_get() {
        panic!("sched: interrupts enabled");
    }
    let intena = c.intena();
    unsafe { context_switch(&mut t.data().context, c.sched_ctx.get()) };
    // We may wake up on a different hart: ask again.
    mycpu().set_intena(intena);
}

fn switch_out(stop: Stop, enq: Enqueue) {
    let t = current();
    let now = now_us();
    SCHED.acquire();
    let si = unsafe { t.si() };
    let cpu = cpuid();
    set_state(si, TaskState::Runnable, now);
    if stop == Stop::Preempted {
        si.stats.preemptions += 1;
    }
    let info = TaskInfo { reason: enq, nice: si.nice, cpu };
    let p = policy();
    p.stopped(cpu, t.slot(), stop, now);
    p.enqueue(t.slot(), info, now);
    sched(t);
    SCHED.release();
}

/// Give up the CPU voluntarily (the `yield` system call).
pub fn yield_now() {
    switch_out(Stop::Yielded, Enqueue::Yielded);
}

/// Called on every timer tick (from the timer interrupt handler).
pub fn sched_tick() {
    let slot = mycpu().current();
    if slot == NO_TASK {
        return; // this hart is idle in its scheduler loop
    }
    let t = &TASKS[slot];
    let now = now_us();
    SCHED.acquire();
    let si = unsafe { t.si() };
    if si.state != TaskState::Running {
        SCHED.release();
        return;
    }
    si.ticks += 1;
    let preempt = policy().tick(cpuid(), slot, now);
    SCHED.release();

    // ---- Lab 1, tier 1: preemption ----
    // The policy said the running thread has used up its time slice.
    // Take the CPU away from it: put it back on the run queue (with reason
    // `Stop::Preempted` / `Enqueue::Preempted`) and switch to the scheduler.
    // BEGIN SOLUTION
    if preempt {
        switch_out(Stop::Preempted, Enqueue::Preempted);
    }
    // END SOLUTION
    // STUDENT: let _ = preempt; // TODO (tier 1): preempt the thread if asked to
}

/// Sleep on `chan` (any address that identifies what we wait for), releasing
/// `guard`'s lock while asleep and re-acquiring it before returning.
///
/// Like a condition variable: always call this in a loop that re-checks the
/// condition, because wakeups can be spurious (e.g. `kill`).
pub fn sleep<'a, T: ?Sized>(chan: usize, guard: SpinLockGuard<'a, T>) -> SpinLockGuard<'a, T> {
    let lk = guard.spinlock();
    let t = current();
    let now = now_us();
    SCHED.acquire();
    // Holding SCHED, so no wakeup can slip in between releasing the
    // condition lock and going to sleep (no lost wakeups).
    drop(guard);
    let si = unsafe { t.si() };
    si.chan = chan;
    set_state(si, TaskState::Sleeping, now);
    policy().stopped(cpuid(), t.slot(), Stop::Blocked, now);
    sched(t);
    unsafe { t.si().chan = 0 };
    SCHED.release();
    lk.lock()
}

/// Wake every thread sleeping on `chan`.
pub fn wakeup(chan: usize) {
    wakeup_n(chan, usize::MAX);
}

/// Wake at most `n` threads sleeping on `chan`; returns how many woke.
pub fn wakeup_n(chan: usize, n: usize) -> usize {
    SCHED.acquire();
    let k = wakeup_locked(chan, n);
    SCHED.release();
    if k > 0 {
        kick_idle();
    }
    k
}

fn wakeup_locked(chan: usize, n: usize) -> usize {
    let now = now_us();
    let cpu = cpuid();
    let mut k = 0;
    for t in TASKS.iter() {
        if k >= n {
            break;
        }
        let si = unsafe { t.si() };
        if si.state == TaskState::Sleeping && si.chan == chan {
            si.chan = 0;
            set_state(si, TaskState::Runnable, now);
            let info = TaskInfo { reason: Enqueue::Woken, nice: si.nice, cpu };
            policy().enqueue(t.slot(), info, now);
            k += 1;
        }
    }
    k
}

/// Wake idle harts so they look at the run queue again.
fn kick_idle() {
    push_off();
    let me = cpuid();
    pop_off();
    let mut mask = 0;
    for h in 0..MAX_CPUS {
        let c = cpu(h);
        if h != me && c.online.load(Ordering::Acquire) && c.idle.load(Ordering::Acquire) {
            mask |= 1 << h;
        }
    }
    if mask != 0 {
        crate::sbi::send_ipi(mask);
    }
}

/// Mark `t` as killed; if it is asleep, wake it so it notices.
pub fn kill(t: &Task) {
    t.killed.store(true, Ordering::Release);
    let now = now_us();
    SCHED.acquire();
    let si = unsafe { t.si() };
    if si.state == TaskState::Sleeping {
        si.chan = 0;
        set_state(si, TaskState::Runnable, now);
        let info = TaskInfo { reason: Enqueue::Woken, nice: si.nice, cpu: cpuid() };
        policy().enqueue(t.slot(), info, now);
    }
    SCHED.release();
    kick_idle();
}

/// End the calling thread. `guard` (normally the process WAIT_LOCK) is
/// released only after the thread is marked dead, so whoever waits for it
/// under that lock cannot miss the event; `wake_chan` is woken.
pub fn exit_current<T: ?Sized>(code: i32, guard: SpinLockGuard<'_, T>, wake_chan: usize) -> ! {
    let t = current();
    unsafe { t.data().exit_code = code };
    let now = now_us();
    SCHED.acquire();
    wakeup_locked(wake_chan, usize::MAX);
    drop(guard);
    let si = unsafe { t.si() };
    set_state(si, TaskState::Zombie, now);
    policy().stopped(cpuid(), t.slot(), Stop::Exited, now);
    sched(t);
    panic!("zombie thread {} ran again", t.tid());
}

/// Serialises kernel-thread exit against `join_kernel_thread`.
static KTHREAD_LOCK: crate::sync::SpinLock<()> = crate::sync::SpinLock::new("kthread", ());

fn exit_kernel_thread() -> ! {
    let g = KTHREAD_LOCK.lock();
    let chan = current() as *const Task as usize;
    exit_current(0, g, chan)
}

/// Wait for kernel thread `tid` to finish and free its slot.
pub fn join_kernel_thread(tid: usize) -> Option<i32> {
    let t = by_tid(tid)?;
    let mut g = KTHREAD_LOCK.lock();
    while state_of(t) != TaskState::Zombie {
        g = sleep(t as *const Task as usize, g);
    }
    drop(g);
    Some(reap(t))
}

/// Release a Zombie's slot and return its exit code.
pub fn reap(t: &Task) -> i32 {
    SCHED.acquire();
    let si = unsafe { t.si() };
    assert_eq!(si.state, TaskState::Zombie, "reap: thread {} is not a zombie", t.tid());
    let d = unsafe { t.data() };
    let code = d.exit_code;
    let process = d.process.take();
    si.state = TaskState::Unused;
    si.tid = 0;
    t.tid.store(0, Ordering::Relaxed);
    SCHED.release();
    drop(process); // may free the address space: do it without SCHED
    code
}

/// State of `t` (racy snapshot, for diagnostics and wait loops under other locks).
pub fn state_of(t: &Task) -> TaskState {
    SCHED.acquire();
    let s = unsafe { t.si().state };
    SCHED.release();
    s
}

/// Change the nice value of a thread (takes effect at its next enqueue).
pub fn set_nice(t: &Task, nice: i32) {
    SCHED.acquire();
    unsafe { t.si().nice = nice.clamp(abi::limits::NICE_MIN, abi::limits::NICE_MAX) };
    SCHED.release();
}

pub fn nice_of(t: &Task) -> i32 {
    SCHED.acquire();
    let n = unsafe { t.si().nice };
    SCHED.release();
    n
}

/// Scheduling statistics of a thread (with time spent in the current state).
#[allow(dead_code)] // used by sched_stats (Lab 1, tier 2)
pub fn stats_of(t: &Task) -> abi::TaskStats {
    let now = now_us();
    SCHED.acquire();
    let si = unsafe { t.si() };
    let mut st = si.stats;
    let dt = now.saturating_sub(si.last_change_us);
    match si.state {
        TaskState::Running => st.run_us += dt,
        TaskState::Runnable => st.wait_us += dt,
        _ => {}
    }
    SCHED.release();
    st
}

/// Find a live thread by tid.
pub fn by_tid(tid: usize) -> Option<&'static Task> {
    if tid == 0 {
        return None;
    }
    TASKS.iter().find(|t| t.tid() == tid)
}

// ---------------------------------------------------------------------------
// The per-CPU scheduler loop
// ---------------------------------------------------------------------------

/// Each hart ends up here after booting and never leaves: ask the policy for
/// a thread, run it until it gives the CPU back, repeat.
pub fn scheduler_loop() -> ! {
    let c = mycpu();
    c.set_current(NO_TASK);
    c.online.store(true, Ordering::Release);
    loop {
        // Let pending interrupts (e.g. a disk completion that wakes a
        // thread) in, then decide with interrupts off.
        intr_on();
        intr_off();
        SCHED.acquire();
        let now = now_us();
        let me = cpuid();
        match policy().pick_next(me, now) {
            Some(slot) => {
                if slot >= NTASK {
                    panic!("scheduler '{}' picked task id {} >= {}", policy_name(), slot, NTASK);
                }
                let t = &TASKS[slot];
                let si = unsafe { t.si() };
                if si.state != TaskState::Runnable {
                    panic!(
                        "scheduler '{}' picked task {} (tid {}, '{}') which is {:?}, not Runnable. \
                         Did it get enqueued twice, or not removed from the queue?",
                        policy_name(),
                        slot,
                        si.tid,
                        t.name(),
                        si.state
                    );
                }
                set_state(si, TaskState::Running, now);
                si.cpu = me;
                si.stats.dispatches += 1;
                if si.stats.dispatches == 1 {
                    si.stats.first_run_us = now.saturating_sub(si.created_us);
                }
                c.set_current(slot);
                unsafe { context_switch(c.sched_ctx.get(), &t.data().context) };
                // The thread gave the CPU back; SCHED is held again.
                c.set_current(NO_TASK);
                // Stop using its page table before anyone can free it.
                crate::mm::kvm::switch_to_kernel();
                SCHED.release();
            }
            None => {
                c.idle.store(true, Ordering::Release);
                SCHED.release(); // interrupts stay off: wfi still wakes on them
                let t0 = now_us();
                wfi();
                c.idle_us.fetch_add(now_us() - t0, Ordering::Relaxed);
                c.idle.store(false, Ordering::Release);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Introspection
// ---------------------------------------------------------------------------

/// One row per live thread (for `getprocs` / `ps`).
pub fn snapshot() -> Vec<abi::ProcInfo> {
    let mut v = Vec::new();
    // Collect under SCHED, then fill in process details without it.
    let mut rows: Vec<(usize, abi::ProcInfo)> = Vec::new();
    SCHED.acquire();
    for t in TASKS.iter() {
        let si = unsafe { t.si() };
        let state = match si.state {
            TaskState::Runnable => abi::pstate::RUNNABLE,
            TaskState::Running => abi::pstate::RUNNING,
            TaskState::Sleeping => abi::pstate::SLEEPING,
            TaskState::Zombie => abi::pstate::ZOMBIE,
            _ => continue,
        };
        let mut info = abi::ProcInfo::zeroed();
        info.tid = si.tid as i32;
        info.nice = si.nice;
        info.state = state;
        info.cpu = if si.state == TaskState::Running { si.cpu as i8 } else { -1 };
        info.ticks = si.ticks;
        info.name = unsafe { t.data().name };
        rows.push((t.slot(), info));
    }
    SCHED.release();
    for (slot, mut info) in rows {
        // The thread may have died meanwhile; process() is then None.
        if let Some(p) = TASKS[slot].process() {
            info.pid = p.pid as i32;
            info.ppid = p.ppid() as i32;
            info.mem_pages = p.resident_pages() as u32;
        }
        v.push(info);
    }
    v
}

/// Print the thread table (Ctrl-P on the console). Deliberately lock-free so
/// it works even when the system is wedged.
pub fn procdump() {
    println!();
    println!("tid  state     cpu nice ticks  name   (policy: {})", policy_name());
    for t in TASKS.iter() {
        let si = unsafe { &*t.sched.get() };
        if si.state == TaskState::Unused {
            continue;
        }
        let cpu = if si.state == TaskState::Running { si.cpu as isize } else { -1 };
        print!("{:<4} {:<9} {:>3} {:>4} {:>5}  {}", si.tid, alloc::format!("{:?}", si.state), cpu, si.nice, si.ticks, t.name());
        if si.state == TaskState::Sleeping {
            print!("  (chan {:#x})", si.chan);
        }
        println!();
    }
}
