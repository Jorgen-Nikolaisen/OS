//! # Lab 1: CPU scheduling
//!
//! The kernel decides *when* a scheduling decision is needed; a
//! [`Scheduler`] decides *which* thread runs next. Every policy in this crate
//! implements the same trait, and the kernel picks one at boot
//! (`make run SCHED=rr`). Because the policies are plain Rust with no
//! hardware access, they can also be tested on your own machine with the
//! simulator in [`sim`] (`cargo test` in this directory) before you ever
//! boot the OS.
//!
//! ## The contract between kernel and policy
//!
//! The kernel (and the simulator) promise to call the policy like this:
//!
//! 1. A new thread is created: `enqueue(t, Enqueue::New)`.
//! 2. A CPU needs work: `pick_next(cpu)`. The returned thread runs on that
//!    CPU until it stops. Return `None` if nothing is runnable.
//! 3. A timer tick (every [`TICK_US`] µs) on a CPU running `t`:
//!    `tick(cpu, t)`. Return `true` to preempt `t`.
//! 4. Whenever `t` stops running: `stopped(cpu, t, why)` where `why` is
//!    * `Preempted` - your `tick` returned true; followed by `enqueue(t, Preempted)`,
//!    * `Yielded` - it called `yield`; followed by `enqueue(t, Yielded)`,
//!    * `Blocked` - it went to sleep; later `enqueue(t, Woken)` (maybe on another CPU),
//!    * `Exited` - it is gone; its [`TaskId`] may be reused for a new thread.
//!
//! So a thread is either *running* (returned by `pick_next`, not yet
//! stopped), *queued* (enqueued, not yet picked) or *blocked/gone*. A policy
//! must never return a thread from `pick_next` that is not queued.
//!
//! All calls happen with a global scheduler lock held, so a policy is never
//! called concurrently - even on a multi-core machine. Keep the methods
//! short: they run with interrupts disabled.
//!
//! ## Tiers
//!
//! | tier | policy | file | points |
//! |------|--------|------|--------|
//! | given | FIFO (non-preemptive) | `fifo.rs` | - |
//! | 1 | Round robin + kernel preemption | `rr.rs`, `kernel/src/task/mod.rs` | 15 |
//! | 2 | Priority with aging | `priority.rs` | 10 |
//! | 2 | Multi-level feedback queue | `mlfq.rs` | 15 |
//! | 2 | `sched_stats` system call | `kernel/src/syscall/proc.rs` | 5 |
//! | 3 | Lottery | `lottery.rs` | 10 |
//! | 3 | Stride | `stride.rs` | 10 |
//! | 4 | Completely Fair Scheduler | `cfs.rs` | 20 |
//! | 4 | Per-CPU run queues with load balancing | `percpu.rs` | 15 |
//!
//! See `docs/labs/lab1-scheduling.md` for the full assignment.
#![allow(dead_code)] // the stubs of the student version leave helpers unused until they are implemented
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

use alloc::boxed::Box;

pub mod cfs;
pub mod fifo;
pub mod lottery;
pub mod mlfq;
pub mod percpu;
pub mod priority;
pub mod rand;
pub mod rr;
pub mod stride;
pub mod weights;

#[cfg(feature = "std")]
pub mod sim;

/// Identifies a thread. It is a small integer `< MAX_TASKS` (the kernel's
/// task-table slot), so you can use it to index a `Vec`. It is only unique
/// while the thread exists: after `stopped(.., Exited)` it may be reused.
pub type TaskId = usize;

/// Identifies a CPU (hart), `0..MAX_CPUS`.
pub type CpuId = usize;

/// Microseconds since boot.
pub type Time = u64;

/// Upper bound on `TaskId` values.
pub const MAX_TASKS: usize = 64;

/// Upper bound on `CpuId` values.
pub const MAX_CPUS: usize = 8;

/// The timer interrupt period (one "tick").
pub const TICK_US: Time = 10_000;

/// Why a thread is being put on the run queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enqueue {
    /// The thread was just created.
    New,
    /// It was blocked (sleeping, waiting for I/O, ...) and woke up.
    Woken,
    /// The policy's `tick` asked for it to be preempted.
    Preempted,
    /// It gave up the CPU voluntarily (`yield`).
    Yielded,
}

/// Why a thread stopped running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Preempted,
    Yielded,
    Blocked,
    Exited,
}

/// Extra information passed to [`Scheduler::enqueue`].
#[derive(Clone, Copy, Debug)]
pub struct TaskInfo {
    pub reason: Enqueue,
    /// The thread's nice value, -20 (high priority) ..= 19 (low priority).
    pub nice: i32,
    /// The CPU doing the enqueue (where the thread last ran, or the CPU that
    /// created / woke it).
    pub cpu: CpuId,
}

/// A CPU scheduling policy. See the crate documentation for when each
/// method is called.
pub trait Scheduler: Send {
    /// Short name, e.g. `"rr"`.
    fn name(&self) -> &'static str;

    /// Make `task` runnable: put it on the run queue.
    fn enqueue(&mut self, task: TaskId, info: TaskInfo, now: Time);

    /// Choose the next thread to run on `cpu` and remove it from the run
    /// queue. `None` means the CPU should idle.
    fn pick_next(&mut self, cpu: CpuId, now: Time) -> Option<TaskId>;

    /// A timer tick while `task` runs on `cpu`. Return `true` to preempt it.
    fn tick(&mut self, _cpu: CpuId, _task: TaskId, _now: Time) -> bool {
        false
    }

    /// `task` stopped running on `cpu`.
    fn stopped(&mut self, _cpu: CpuId, _task: TaskId, _why: Stop, _now: Time) {}
}

/// Names accepted by [`by_name`], in tier order.
pub const POLICIES: &[&str] = &["fifo", "rr", "prio", "mlfq", "lottery", "stride", "cfs", "percpu"];

/// Construct a policy by name (used by the kernel's `sched=` boot option and
/// by the simulator). `ncpus` is the number of CPUs that will call
/// `pick_next`.
pub fn by_name(name: &str, ncpus: usize) -> Option<Box<dyn Scheduler>> {
    let ncpus = ncpus.clamp(1, MAX_CPUS);
    Some(match name {
        "fifo" => Box::new(fifo::Fifo::new()),
        "rr" => Box::new(rr::RoundRobin::new(rr::DEFAULT_QUANTUM_TICKS)),
        "prio" | "priority" => Box::new(priority::Priority::new()),
        "mlfq" => Box::new(mlfq::Mlfq::new(mlfq::MlfqConfig::default())),
        "lottery" => Box::new(lottery::Lottery::new(0x5eed)),
        "stride" => Box::new(stride::Stride::new()),
        "cfs" => Box::new(cfs::Cfs::new(cfs::CfsConfig::default())),
        "percpu" => Box::new(percpu::PerCpu::new(ncpus)),
        _ => return None,
    })
}
